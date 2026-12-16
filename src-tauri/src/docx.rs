use crate::error::ViewerError;
use crate::fs_readonly::open_readonly;
use serde::Serialize;
use std::io::Read;
use std::path::Path;

const MAX_DOCX_BYTES: u64 = 100 * 1024 * 1024; // 100 MB cap for in-memory mammoth conversion

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocxMeta {
    pub file_size: u64,
}

/// Validates ZIP signature (PK\x03\x04) and size guard for DOCX files.
pub fn validate_docx(path: &Path) -> Result<DocxMeta, ViewerError> {
    let mut file = open_readonly(path)?;
    let file_size = file
        .metadata()
        .map_err(|e| ViewerError::from_io(path, &e))?
        .len();

    if file_size > MAX_DOCX_BYTES {
        return Err(ViewerError::too_large(
            path,
            MAX_DOCX_BYTES / (1024 * 1024),
            "DOCX documents over 100 MB cannot be safely converted in memory.",
        ));
    }

    if file_size < 4 {
        return Err(ViewerError::corrupt(
            path,
            "This DOCX file is empty or truncated.",
        ));
    }

    let mut magic = [0u8; 4];
    file.read_exact(&mut magic)
        .map_err(|e| ViewerError::from_io(path, &e))?;

    if &magic != b"PK\x03\x04" {
        return Err(ViewerError::corrupt(
            path,
            "Invalid DOCX archive header. The file may be corrupted or an older binary .doc file.",
        ));
    }

    Ok(DocxMeta { file_size })
}

pub fn read_docx_bytes(path: &Path) -> Result<Vec<u8>, ViewerError> {
    let meta = validate_docx(path)?;
    let mut file = open_readonly(path)?;
    let mut buf = Vec::with_capacity(meta.file_size as usize);
    file.read_to_end(&mut buf)
        .map_err(|e| ViewerError::from_io(path, &e))?;
    Ok(buf)
}
