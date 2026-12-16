use crate::encoding::{decode_bytes, detect_encoding, looks_binary, DetectedEncoding};
use crate::error::ViewerError;
use crate::fs_readonly::open_readonly;
use serde::Serialize;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

const CSV_STRIDE: usize = 32;
const INITIAL_SYNC_ROWS: usize = 200;
const READER_BUF_CAP: usize = 1024 * 1024; // 1 MB buffered streaming

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CsvOpenResult {
    pub doc_id: u64,
    pub file_size: u64,
    pub encoding: DetectedEncoding,
    pub delimiter: String,
    pub headers: Vec<String>,
    pub initial_rows: Vec<Vec<String>>,
    pub total_rows: u64,
    pub indexing_done: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CsvIndexProgress {
    pub doc_id: u64,
    pub total_rows: u64,
    pub bytes_read: u64,
    pub file_size: u64,
    pub done: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CsvRowsResponse {
    pub start_row: u64,
    pub rows: Vec<Vec<String>>,
    pub total_rows: u64,
    pub col_count: usize,
}

pub struct CsvIndex {
    pub doc_id: u64,
    pub path: PathBuf,
    pub delimiter: u8,
    pub encoding: DetectedEncoding,
    pub file_size: u64,
    pub col_count: AtomicU64,
    /// Byte offset of every `CSV_STRIDE`-th data row (0, 32, 64, ...).
    pub checkpoints: RwLock<Vec<u64>>,
    pub total_rows: AtomicU64,
    pub indexing_done: AtomicBool,
    pub cancel_flag: AtomicBool,
}

impl CsvIndex {
    pub fn cancel(&self) {
        self.cancel_flag.store(true, Ordering::Relaxed);
    }

    /// Reads `[start_row .. start_row + count]` directly from disk using the strided byte-offset index.
    pub fn read_row_range(&self, start_row: u64, count: usize) -> Result<CsvRowsResponse, ViewerError> {
        let total = self.total_rows.load(Ordering::Acquire);
        if total == 0 || start_row >= total || count == 0 {
            return Ok(CsvRowsResponse {
                start_row,
                rows: Vec::new(),
                total_rows: total,
                col_count: self.col_count.load(Ordering::Acquire) as usize,
            });
        }

        let cp_idx = (start_row as usize) / CSV_STRIDE;
        let skip = (start_row as usize) % CSV_STRIDE;

        let start_offset = {
            let cps = self.checkpoints.read().unwrap_or_else(|e| e.into_inner());
            if cp_idx >= cps.len() {
                return Ok(CsvRowsResponse {
                    start_row,
                    rows: Vec::new(),
                    total_rows: total,
                    col_count: self.col_count.load(Ordering::Acquire) as usize,
                });
            }
            cps[cp_idx]
        };

        let mut file = open_readonly(&self.path)?;
        file.seek(SeekFrom::Start(start_offset))
            .map_err(|e| ViewerError::from_io(&self.path, &e))?;

        let mut reader = csv::ReaderBuilder::new()
            .delimiter(self.delimiter)
            .has_headers(false)
            .flexible(true)
            .from_reader(BufReader::with_capacity(64 * 1024, file));

        let mut record = csv::ByteRecord::new();
        for _ in 0..skip {
            match reader.read_byte_record(&mut record) {
                Ok(true) => {}
                Ok(false) => {
                    return Ok(CsvRowsResponse {
                        start_row,
                        rows: Vec::new(),
                        total_rows: self.total_rows.load(Ordering::Acquire),
                        col_count: self.col_count.load(Ordering::Acquire) as usize,
                    });
                }
                Err(e) => {
                    return Err(ViewerError::corrupt(
                        &self.path,
                        format!("Malformed CSV row near row {}: {}", start_row + 1, e),
                    ));
                }
            }
        }

        let mut rows = Vec::with_capacity(count.min(500));
        let mut max_cols = self.col_count.load(Ordering::Acquire) as usize;

        for _ in 0..count {
            match reader.read_byte_record(&mut record) {
                Ok(true) => {
                    let row = decode_record(&record, self.encoding);
                    if row.len() > max_cols {
                        max_cols = row.len();
                    }
                    rows.push(row);
                }
                Ok(false) => break,
                Err(e) => {
                    return Err(ViewerError::corrupt(
                        &self.path,
                        format!("Malformed CSV row near row {}: {}", start_row + 1, e),
                    ));
                }
            }
        }

        self.col_count.fetch_max(max_cols as u64, Ordering::Relaxed);

        Ok(CsvRowsResponse {
            start_row,
            rows,
            total_rows: self.total_rows.load(Ordering::Acquire),
            col_count: self.col_count.load(Ordering::Acquire) as usize,
        })
    }
}

fn decode_record(record: &csv::ByteRecord, encoding: DetectedEncoding) -> Vec<String> {
    record
        .iter()
        .map(|field| decode_bytes(field, encoding))
        .collect()
}

pub fn delimiter_label(delim: u8) -> &'static str {
    match delim {
        b',' => "Comma (,)",
        b'\t' => "Tab (\\t)",
        b';' => "Semicolon (;)",
        b'|' => "Pipe (|)",
        _ => "Custom",
    }
}

/// Auto-detect delimiter across the first 64 KB sample using quote-aware record parsing.
pub fn detect_delimiter(sample: &[u8], ext: &str) -> u8 {
    let candidates: [u8; 4] = if ext == "tsv" || ext == "tab" {
        [b'\t', b',', b';', b'|']
    } else {
        [b',', b'\t', b';', b'|']
    };

    let mut best_delim = candidates[0];
    let mut best_score: i64 = -1;

    for &cand in &candidates {
        let mut rdr = csv::ReaderBuilder::new()
            .delimiter(cand)
            .has_headers(false)
            .flexible(true)
            .from_reader(sample);

        let mut rec = csv::ByteRecord::new();
        let mut counts = Vec::with_capacity(40);
        while counts.len() < 40 {
            match rdr.read_byte_record(&mut rec) {
                Ok(true) => counts.push(rec.len()),
                _ => break,
            }
        }

        // Ignore the last record in the 64 KB slice if it might be cut mid-line
        if counts.len() > 2 && sample.len() >= 60 * 1024 {
            counts.pop();
        }

        if counts.is_empty() {
            continue;
        }

        let first = counts[0];
        if first <= 1 {
            continue;
        }

        let consistent = counts.iter().filter(|&&c| c == first).count();
        // Reward consistent column counts > 1; prefer first candidate on ties
        let score = (consistent as i64) * 100 + (first.min(50) as i64);
        if score > best_score {
            best_score = score;
            best_delim = cand;
        }
    }

    best_delim
}

/// Opens a CSV/TSV file instantly: sniffs encoding & delimiter, parses header + initial 200 rows
/// synchronously, and spawns a background thread to finish strided indexing for 500 MB+ files.
pub fn open_csv(
    path: &Path,
    doc_id: u64,
    app_handle: Option<AppHandle>,
) -> Result<(Arc<CsvIndex>, CsvOpenResult), ViewerError> {
    let mut file = open_readonly(path)?;
    let file_size = file
        .metadata()
        .map_err(|e| ViewerError::from_io(path, &e))?
        .len();

    let mut sample = vec![0u8; (file_size as usize).min(64 * 1024)];
    let sample_len = file
        .read(&mut sample)
        .map_err(|e| ViewerError::from_io(path, &e))?;
    sample.truncate(sample_len);

    if looks_binary(&sample) {
        return Err(ViewerError::corrupt(
            path,
            "This file contains binary NUL bytes and does not appear to be a valid text CSV/TSV.",
        ));
    }

    let (encoding, bom_len) = detect_encoding(&sample);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let delimiter = detect_delimiter(&sample[bom_len..], &ext);

    file.seek(SeekFrom::Start(bom_len as u64))
        .map_err(|e| ViewerError::from_io(path, &e))?;

    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .from_reader(BufReader::with_capacity(READER_BUF_CAP, file));

    let mut record = csv::ByteRecord::new();

    // Parse sticky header row (row 0)
    let headers = match reader.read_byte_record(&mut record) {
        Ok(true) => decode_record(&record, encoding),
        Ok(false) => Vec::new(),
        Err(e) => {
            return Err(ViewerError::corrupt(
                path,
                format!("Failed to parse CSV header: {}", e),
            ));
        }
    };

    let mut col_count = headers.len();
    let mut initial_rows = Vec::with_capacity(INITIAL_SYNC_ROWS);
    let mut checkpoints = Vec::with_capacity(1024);
    let mut row_idx: u64 = 0;
    let mut reached_eof = false;

    while (row_idx as usize) < INITIAL_SYNC_ROWS {
        match reader.read_byte_record(&mut record) {
            Ok(true) => {
                let byte_pos = (bom_len as u64) + record.position().map(|p| p.byte()).unwrap_or(0);
                if (row_idx as usize) % CSV_STRIDE == 0 {
                    checkpoints.push(byte_pos);
                }
                let decoded = decode_record(&record, encoding);
                if decoded.len() > col_count {
                    col_count = decoded.len();
                }
                initial_rows.push(decoded);
                row_idx += 1;
            }
            Ok(false) => {
                reached_eof = true;
                break;
            }
            Err(e) => {
                return Err(ViewerError::corrupt(
                    path,
                    format!("CSV parse error at row {}: {}", row_idx + 2, e),
                ));
            }
        }
    }

    let index = Arc::new(CsvIndex {
        doc_id,
        path: path.to_path_buf(),
        delimiter,
        encoding,
        file_size,
        col_count: AtomicU64::new(col_count as u64),
        checkpoints: RwLock::new(checkpoints),
        total_rows: AtomicU64::new(row_idx),
        indexing_done: AtomicBool::new(reached_eof),
        cancel_flag: AtomicBool::new(false),
    });

    if !reached_eof {
        let idx_bg = Arc::clone(&index);
        let bom_u64 = bom_len as u64;
        std::thread::spawn(move || {
            let mut rec = csv::ByteRecord::new();
            let mut local_row = row_idx;
            let mut batch_cps = Vec::with_capacity(256);
            let mut last_emit = Instant::now();

            loop {
                if idx_bg.cancel_flag.load(Ordering::Relaxed) {
                    return;
                }

                match reader.read_byte_record(&mut rec) {
                    Ok(true) => {
                        if (local_row as usize) % CSV_STRIDE == 0 {
                            let byte_pos =
                                bom_u64 + rec.position().map(|p| p.byte()).unwrap_or(0);
                            batch_cps.push(byte_pos);
                        }
                        if rec.len() as u64 > idx_bg.col_count.load(Ordering::Relaxed) {
                            idx_bg.col_count.fetch_max(rec.len() as u64, Ordering::Relaxed);
                        }
                        local_row += 1;

                        if batch_cps.len() >= 256 {
                            {
                                let mut cps =
                                    idx_bg.checkpoints.write().unwrap_or_else(|e| e.into_inner());
                                cps.append(&mut batch_cps);
                            }
                            idx_bg.total_rows.store(local_row, Ordering::Release);

                            if let Some(ref handle) = app_handle {
                                if last_emit.elapsed() >= Duration::from_millis(120) {
                                    let bytes_read = bom_u64
                                        + rec.position().map(|p| p.byte()).unwrap_or(0);
                                    let _ = handle.emit(
                                        "csv-index-progress",
                                        CsvIndexProgress {
                                            doc_id: idx_bg.doc_id,
                                            total_rows: local_row,
                                            bytes_read,
                                            file_size: idx_bg.file_size,
                                            done: false,
                                        },
                                    );
                                    last_emit = Instant::now();
                                }
                            }
                        }
                    }
                    Ok(false) | Err(_) => {
                        break;
                    }
                }
            }

            if !batch_cps.is_empty() {
                let mut cps = idx_bg.checkpoints.write().unwrap_or_else(|e| e.into_inner());
                cps.append(&mut batch_cps);
            }
            idx_bg.total_rows.store(local_row, Ordering::Release);
            idx_bg.indexing_done.store(true, Ordering::Release);

            if let Some(ref handle) = app_handle {
                if !idx_bg.cancel_flag.load(Ordering::Relaxed) {
                    let _ = handle.emit(
                        "csv-index-progress",
                        CsvIndexProgress {
                            doc_id: idx_bg.doc_id,
                            total_rows: local_row,
                            bytes_read: idx_bg.file_size,
                            file_size: idx_bg.file_size,
                            done: true,
                        },
                    );
                }
            }
        });
    }

    let result = CsvOpenResult {
        doc_id,
        file_size,
        encoding,
        delimiter: delimiter_label(delimiter).into(),
        headers,
        initial_rows,
        total_rows: row_idx,
        indexing_done: reached_eof,
    };

    Ok((index, result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn streams_multiline_quoted_csv_and_seeks_accurately() {
        let dir = std::env::temp_dir().join(format!("glint_test_csv_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("big.csv");

        {
            let mut f = std::fs::File::create(&p).unwrap();
            writeln!(f, "id;name;notes").unwrap();
            for i in 0..500 {
                writeln!(f, "{};\"Item {}\";\"Line A\nLine B {}\"", i, i, i).unwrap();
            }
        }

        let (idx, open_res) = open_csv(&p, 1, None).unwrap();
        assert_eq!(open_res.delimiter, "Semicolon (;)");
        assert_eq!(open_res.headers, vec!["id", "name", "notes"]);
        assert_eq!(open_res.initial_rows.len(), 200);

        // Wait briefly for background indexer to finish 500 rows
        for _ in 0..100 {
            if idx.indexing_done.load(Ordering::Acquire) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }

        assert!(idx.indexing_done.load(Ordering::Acquire));
        assert_eq!(idx.total_rows.load(Ordering::Acquire), 500);

        // Random seek past strided checkpoints
        let page = idx.read_row_range(450, 5).unwrap();
        assert_eq!(page.rows.len(), 5);
        assert_eq!(page.rows[0][0], "450");
        assert_eq!(page.rows[0][2], "Line A\nLine B 450");
        assert_eq!(page.rows[4][0], "454");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
