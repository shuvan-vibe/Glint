use crate::error::ViewerError;
use crate::fs_readonly::open_readonly;
use serde::Serialize;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const MAX_RANGE_CHUNK: u64 = 8 * 1024 * 1024; // 8 MB max per HTTP range read

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfMeta {
    pub file_size: u64,
    pub stream_token: String,
}

/// Validates that the file is a readable PDF (%PDF- signature within first 1024 bytes).
pub fn open_pdf(path: &Path, stream_token: String) -> Result<PdfMeta, ViewerError> {
    let mut file = open_readonly(path)?;
    let file_size = file
        .metadata()
        .map_err(|e| ViewerError::from_io(path, &e))?
        .len();

    if file_size < 5 {
        return Err(ViewerError::corrupt(
            path,
            "This file is empty or too short to be a valid PDF document.",
        ));
    }

    let mut header = [0u8; 1024];
    let n = file
        .read(&mut header)
        .map_err(|e| ViewerError::from_io(path, &e))?;

    if !header[..n].windows(5).any(|w| w == b"%PDF-") {
        return Err(ViewerError::corrupt(
            path,
            "Missing %PDF- header. The file may be corrupted or is not a valid PDF.",
        ));
    }

    Ok(PdfMeta {
        file_size,
        stream_token,
    })
}

/// Reads an inclusive byte range `[start, end_inclusive]` from a read-only file.
pub fn read_file_range(
    path: &Path,
    start: u64,
    end_inclusive: u64,
) -> Result<(Vec<u8>, u64, u64), ViewerError> {
    let mut file = open_readonly(path)?;
    let total_size = file
        .metadata()
        .map_err(|e| ViewerError::from_io(path, &e))?
        .len();

    if total_size == 0 || start >= total_size {
        return Ok((Vec::new(), 0, total_size));
    }

    let clamped_end = end_inclusive
        .min(total_size - 1)
        .min(start.saturating_add(MAX_RANGE_CHUNK - 1));
    let len = (clamped_end - start + 1) as usize;

    file.seek(SeekFrom::Start(start))
        .map_err(|e| ViewerError::from_io(path, &e))?;

    let mut buf = vec![0u8; len];
    let mut read_total = 0;
    while read_total < len {
        let n = file
            .read(&mut buf[read_total..])
            .map_err(|e| ViewerError::from_io(path, &e))?;
        if n == 0 {
            break;
        }
        read_total += n;
    }
    buf.truncate(read_total);

    let actual_end = if read_total == 0 {
        start
    } else {
        start + (read_total as u64) - 1
    };

    Ok((buf, actual_end, total_size))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn rejects_corrupt_pdf_without_header() {
        let dir = std::env::temp_dir().join(format!("glint_test_pdf_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("bad.pdf");
        std::fs::File::create(&p)
            .unwrap()
            .write_all(b"NOT A PDF FILE")
            .unwrap();

        let err = open_pdf(&p, "tok".into()).expect_err("should reject");
        assert_eq!(err.kind, "corrupt");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
