use serde::Serialize;
use std::io;
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerError {
    pub kind: String,
    pub title: String,
    pub message: String,
    pub file_name: Option<String>,
    pub file_size: Option<u64>,
    pub file_type: Option<String>,
    pub can_open_default: bool,
}

impl ViewerError {
    fn base_meta(path: &Path) -> (Option<String>, Option<u64>, Option<String>) {
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .or_else(|| Some(path.to_string_lossy().into_owned()));
        let file_size = std::fs::metadata(path).ok().map(|m| m.len());
        let file_type = path
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
            .or_else(|| Some("No extension".to_string()));
        (file_name, file_size, file_type)
    }

    pub fn from_io(path: &Path, err: &io::Error) -> Self {
        let (file_name, file_size, file_type) = Self::base_meta(path);

        // Win32 ERROR_SHARING_VIOLATION (32) and ERROR_LOCK_VIOLATION (33)
        if matches!(err.raw_os_error(), Some(32) | Some(33)) {
            return Self {
                kind: "locked".into(),
                title: "File is locked by another program".into(),
                message: "Another application currently holds an exclusive lock on this file. Close it there and try again.".into(),
                file_name,
                file_size,
                file_type,
                can_open_default: false,
            };
        }

        match err.kind() {
            io::ErrorKind::NotFound => Self {
                kind: "not_found".into(),
                title: "File not found".into(),
                message: "The file could not be found. It may have been moved, renamed, or deleted.".into(),
                file_name,
                file_size: None,
                file_type,
                can_open_default: false,
            },
            io::ErrorKind::PermissionDenied => Self {
                kind: "permission_denied".into(),
                title: "Access denied".into(),
                message: "Glint does not have permission to read this file.".into(),
                file_name,
                file_size,
                file_type,
                can_open_default: false,
            },
            _ => Self {
                kind: "io_error".into(),
                title: "Could not read file".into(),
                message: format!("Read error: {}", err),
                file_name,
                file_size,
                file_type,
                can_open_default: true,
            },
        }
    }

    pub fn corrupt(path: &Path, detail: impl Into<String>) -> Self {
        let (file_name, file_size, file_type) = Self::base_meta(path);
        Self {
            kind: "corrupt".into(),
            title: "Unable to display file".into(),
            message: detail.into(),
            file_name,
            file_size,
            file_type,
            can_open_default: true,
        }
    }

    pub fn too_large(path: &Path, max_mb: u64, detail: impl Into<String>) -> Self {
        let (file_name, file_size, file_type) = Self::base_meta(path);
        Self {
            kind: "too_large".into(),
            title: format!("File exceeds {} MB viewer limit", max_mb),
            message: detail.into(),
            file_name,
            file_size,
            file_type,
            can_open_default: true,
        }
    }

    pub fn unsupported(path: &Path) -> Self {
        let (file_name, file_size, file_type) = Self::base_meta(path);
        Self {
            kind: "unsupported".into(),
            title: "Unsupported file format".into(),
            message: "Glint does not have a built-in viewer for this file type.".into(),
            file_name,
            file_size,
            file_type,
            can_open_default: true,
        }
    }

    pub fn custom(kind: &str, title: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            title: title.into(),
            message: message.into(),
            file_name: None,
            file_size: None,
            file_type: None,
            can_open_default: false,
        }
    }
}
