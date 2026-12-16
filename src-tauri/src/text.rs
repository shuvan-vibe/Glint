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

const TEXT_STRIDE: usize = 64;
const INITIAL_SYNC_SEGMENTS: usize = 300;
const MAX_SEGMENT_BYTES: usize = 8192; // Protects DOM from 50 MB single-line minified files
const STREAM_BUF_CAP: usize = 1024 * 1024; // 1 MB

#[derive(Debug, Clone, Copy)]
pub struct TextCheckpoint {
    pub byte_offset: u64,
    pub logical_line: u64,
    pub is_continuation: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextLine {
    pub line_number: Option<u64>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextOpenResult {
    pub doc_id: u64,
    pub file_size: u64,
    pub encoding: DetectedEncoding,
    pub total_segments: u64,
    pub initial_lines: Vec<TextLine>,
    pub indexing_done: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextIndexProgress {
    pub doc_id: u64,
    pub total_segments: u64,
    pub bytes_read: u64,
    pub file_size: u64,
    pub done: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextLinesResponse {
    pub start_segment: u64,
    pub lines: Vec<TextLine>,
    pub total_segments: u64,
}

pub struct TextIndex {
    pub doc_id: u64,
    pub path: PathBuf,
    pub encoding: DetectedEncoding,
    pub file_size: u64,
    pub checkpoints: RwLock<Vec<TextCheckpoint>>,
    pub total_segments: AtomicU64,
    pub indexing_done: AtomicBool,
    pub cancel_flag: AtomicBool,
}

impl TextIndex {
    pub fn cancel(&self) {
        self.cancel_flag.store(true, Ordering::Relaxed);
    }

    pub fn read_segment_range(
        &self,
        start_segment: u64,
        count: usize,
    ) -> Result<TextLinesResponse, ViewerError> {
        let total = self.total_segments.load(Ordering::Acquire);
        if total == 0 || start_segment >= total || count == 0 {
            return Ok(TextLinesResponse {
                start_segment,
                lines: Vec::new(),
                total_segments: total,
            });
        }

        let cp_idx = (start_segment as usize) / TEXT_STRIDE;
        let skip = (start_segment as usize) % TEXT_STRIDE;

        let cp = {
            let cps = self.checkpoints.read().unwrap_or_else(|e| e.into_inner());
            if cp_idx >= cps.len() {
                return Ok(TextLinesResponse {
                    start_segment,
                    lines: Vec::new(),
                    total_segments: total,
                });
            }
            cps[cp_idx]
        };

        let mut file = open_readonly(&self.path)?;
        file.seek(SeekFrom::Start(cp.byte_offset))
            .map_err(|e| ViewerError::from_io(&self.path, &e))?;

        let mut reader = BufReader::with_capacity(64 * 1024, file);
        let mut logical_line = cp.logical_line;
        let mut is_cont = cp.is_continuation;
        let mut buf = Vec::with_capacity(MAX_SEGMENT_BYTES + 4);

        for _ in 0..skip {
            let (read_n, ended_nl) = read_one_segment(&mut reader, &mut buf, self.encoding)
                .map_err(|e| ViewerError::from_io(&self.path, &e))?;
            if read_n == 0 {
                return Ok(TextLinesResponse {
                    start_segment,
                    lines: Vec::new(),
                    total_segments: self.total_segments.load(Ordering::Acquire),
                });
            }
            if ended_nl {
                logical_line += 1;
                is_cont = false;
            } else {
                is_cont = true;
            }
        }

        let mut lines = Vec::with_capacity(count.min(500));
        for _ in 0..count {
            let (read_n, ended_nl) = read_one_segment(&mut reader, &mut buf, self.encoding)
                .map_err(|e| ViewerError::from_io(&self.path, &e))?;
            if read_n == 0 {
                break;
            }
            let slice = trim_line_end(&buf);
            let text = decode_bytes(slice, self.encoding);
            lines.push(TextLine {
                line_number: if is_cont { None } else { Some(logical_line) },
                text,
            });
            if ended_nl {
                logical_line += 1;
                is_cont = false;
            } else {
                is_cont = true;
            }
        }

        Ok(TextLinesResponse {
            start_segment,
            lines,
            total_segments: self.total_segments.load(Ordering::Acquire),
        })
    }
}

fn trim_line_end(bytes: &[u8]) -> &[u8] {
    let mut end = bytes.len();
    if end > 0 && bytes[end - 1] == b'\n' {
        end -= 1;
        if end > 0 && bytes[end - 1] == b'\r' {
            end -= 1;
        }
    }
    &bytes[..end]
}

/// Reads up to `\n` or `MAX_SEGMENT_BYTES`, avoiding splitting a UTF-8 multi-byte sequence.
/// Returns `(bytes_consumed, ended_with_newline)`.
fn read_one_segment<R: std::io::BufRead>(
    reader: &mut R,
    out: &mut Vec<u8>,
    encoding: DetectedEncoding,
) -> std::io::Result<(usize, bool)> {
    out.clear();
    let mut total_read = 0usize;

    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok((total_read, false));
        }

        let remaining_cap = MAX_SEGMENT_BYTES.saturating_sub(total_read);
        let search_len = available.len().min(remaining_cap);

        if let Some(pos) = available[..search_len].iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            out.extend_from_slice(&available[..take]);
            reader.consume(take);
            total_read += take;
            return Ok((total_read, true));
        }

        out.extend_from_slice(&available[..search_len]);
        reader.consume(search_len);
        total_read += search_len;

        if total_read >= MAX_SEGMENT_BYTES {
            // If UTF-8, consume up to 3 trailing continuation bytes so we don't split a char
            if matches!(encoding, DetectedEncoding::Utf8 | DetectedEncoding::Utf8Bom) {
                for _ in 0..3 {
                    let next_buf = reader.fill_buf()?;
                    if let Some(&b) = next_buf.first() {
                        if (b & 0xC0) == 0x80 {
                            out.push(b);
                            reader.consume(1);
                            total_read += 1;
                            continue;
                        }
                    }
                    break;
                }
            }
            return Ok((total_read, false));
        }
    }
}

pub fn open_text(
    path: &Path,
    doc_id: u64,
    app_handle: Option<AppHandle>,
) -> Result<(Arc<TextIndex>, TextOpenResult), ViewerError> {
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
            "This file appears to contain binary data rather than plain text.",
        ));
    }

    let (encoding, bom_len) = detect_encoding(&sample);
    file.seek(SeekFrom::Start(bom_len as u64))
        .map_err(|e| ViewerError::from_io(path, &e))?;

    let mut reader = BufReader::with_capacity(STREAM_BUF_CAP, file);
    let mut checkpoints = Vec::with_capacity(1024);
    let mut initial_lines = Vec::with_capacity(INITIAL_SYNC_SEGMENTS);
    let mut seg_idx: u64 = 0;
    let mut logical_line: u64 = 1;
    let mut is_cont = false;
    let mut cur_offset: u64 = bom_len as u64;
    let mut buf = Vec::with_capacity(MAX_SEGMENT_BYTES + 4);
    let mut reached_eof = false;

    while (seg_idx as usize) < INITIAL_SYNC_SEGMENTS {
        let (read_n, ended_nl) = read_one_segment(&mut reader, &mut buf, encoding)
            .map_err(|e| ViewerError::from_io(path, &e))?;
        if read_n == 0 {
            reached_eof = true;
            break;
        }

        if (seg_idx as usize) % TEXT_STRIDE == 0 {
            checkpoints.push(TextCheckpoint {
                byte_offset: cur_offset,
                logical_line,
                is_continuation: is_cont,
            });
        }

        let text = decode_bytes(trim_line_end(&buf), encoding);
        initial_lines.push(TextLine {
            line_number: if is_cont { None } else { Some(logical_line) },
            text,
        });

        cur_offset += read_n as u64;
        seg_idx += 1;
        if ended_nl {
            logical_line += 1;
            is_cont = false;
        } else {
            is_cont = true;
        }
    }

    let index = Arc::new(TextIndex {
        doc_id,
        path: path.to_path_buf(),
        encoding,
        file_size,
        checkpoints: RwLock::new(checkpoints),
        total_segments: AtomicU64::new(seg_idx),
        indexing_done: AtomicBool::new(reached_eof),
        cancel_flag: AtomicBool::new(false),
    });

    if !reached_eof {
        let idx_bg = Arc::clone(&index);
        std::thread::spawn(move || {
            let mut local_seg = seg_idx;
            let mut local_line = logical_line;
            let mut local_cont = is_cont;
            let mut offset = cur_offset;
            let mut seg_buf = Vec::with_capacity(MAX_SEGMENT_BYTES + 4);
            let mut batch = Vec::with_capacity(256);
            let mut last_emit = Instant::now();

            loop {
                if idx_bg.cancel_flag.load(Ordering::Relaxed) {
                    return;
                }

                match read_one_segment(&mut reader, &mut seg_buf, encoding) {
                    Ok((0, _)) | Err(_) => break,
                    Ok((read_n, ended_nl)) => {
                        if (local_seg as usize) % TEXT_STRIDE == 0 {
                            batch.push(TextCheckpoint {
                                byte_offset: offset,
                                logical_line: local_line,
                                is_continuation: local_cont,
                            });
                        }
                        offset += read_n as u64;
                        local_seg += 1;
                        if ended_nl {
                            local_line += 1;
                            local_cont = false;
                        } else {
                            local_cont = true;
                        }

                        if batch.len() >= 256 {
                            {
                                let mut cps = idx_bg
                                    .checkpoints
                                    .write()
                                    .unwrap_or_else(|e| e.into_inner());
                                cps.append(&mut batch);
                            }
                            idx_bg.total_segments.store(local_seg, Ordering::Release);

                            if let Some(ref handle) = app_handle {
                                if last_emit.elapsed() >= Duration::from_millis(120) {
                                    let _ = handle.emit(
                                        "text-index-progress",
                                        TextIndexProgress {
                                            doc_id: idx_bg.doc_id,
                                            total_segments: local_seg,
                                            bytes_read: offset,
                                            file_size: idx_bg.file_size,
                                            done: false,
                                        },
                                    );
                                    last_emit = Instant::now();
                                }
                            }
                        }
                    }
                }
            }

            if !batch.is_empty() {
                let mut cps = idx_bg
                    .checkpoints
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                cps.append(&mut batch);
            }
            idx_bg.total_segments.store(local_seg, Ordering::Release);
            idx_bg.indexing_done.store(true, Ordering::Release);

            if let Some(ref handle) = app_handle {
                if !idx_bg.cancel_flag.load(Ordering::Relaxed) {
                    let _ = handle.emit(
                        "text-index-progress",
                        TextIndexProgress {
                            doc_id: idx_bg.doc_id,
                            total_segments: local_seg,
                            bytes_read: idx_bg.file_size,
                            file_size: idx_bg.file_size,
                            done: true,
                        },
                    );
                }
            }
        });
    }

    let result = TextOpenResult {
        doc_id,
        file_size,
        encoding,
        total_segments: seg_idx,
        initial_lines,
        indexing_done: reached_eof,
    };

    Ok((index, result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn indexes_multiline_and_long_minified_lines() {
        let dir = std::env::temp_dir().join(format!("glint_test_txt_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("log.txt");

        {
            let mut f = std::fs::File::create(&p).unwrap();
            for i in 1..=400 {
                writeln!(f, "log entry {}", i).unwrap();
            }
            // Add a 20 KB single minified line
            let long_line = "x".repeat(20_000);
            writeln!(f, "{}", long_line).unwrap();
            writeln!(f, "after long line").unwrap();
        }

        let (idx, open_res) = open_text(&p, 1, None).unwrap();
        assert_eq!(open_res.initial_lines.len(), 300);

        for _ in 0..100 {
            if idx.indexing_done.load(Ordering::Acquire) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }

        // 400 normal lines + 3 segments for 20,000 bytes (8192 + 8192 + 3616) + 1 final line = 404
        assert_eq!(idx.total_segments.load(Ordering::Acquire), 404);

        let tail = idx.read_segment_range(400, 4).unwrap();
        assert_eq!(tail.lines.len(), 4);
        assert_eq!(tail.lines[0].line_number, Some(401));
        assert_eq!(tail.lines[1].line_number, None); // continuation
        assert_eq!(tail.lines[2].line_number, None); // continuation
        assert_eq!(tail.lines[3].line_number, Some(402));
        assert_eq!(tail.lines[3].text, "after long line");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
