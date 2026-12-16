use crate::error::ViewerError;
use serde::Serialize;
use std::cmp::Ordering;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FormatKind {
    Pdf,
    Csv,
    Spreadsheet,
    Docx,
    Text,
    Image,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderNavInfo {
    pub current_index: usize,
    pub total: usize,
    pub prev_path: Option<String>,
    pub next_path: Option<String>,
}

/// THE ONLY file opener for user documents in Glint.
/// Strictly enforces OS read-only access (GENERIC_READ) and allows concurrent
/// read/write/delete sharing on Windows so Glint never locks or mutates files.
pub fn open_readonly(path: &Path) -> Result<File, ViewerError> {
    let meta = std::fs::metadata(path).map_err(|e| ViewerError::from_io(path, &e))?;
    if meta.is_dir() {
        return Err(ViewerError::custom(
            "io_error",
            "Cannot open a folder",
            "Please select a file rather than a directory.",
        ));
    }

    let mut opts = OpenOptions::new();
    opts.read(true).write(false).create(false).append(false).truncate(false);

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ (1) | FILE_SHARE_WRITE (2) | FILE_SHARE_DELETE (4)
        opts.share_mode(1 | 2 | 4);
    }

    opts.open(path).map_err(|e| ViewerError::from_io(path, &e))
}

pub fn detect_format(path: &Path) -> Option<FormatKind> {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        let lower = ext.to_ascii_lowercase();
        return match lower.as_str() {
            "pdf" => Some(FormatKind::Pdf),
            "csv" | "tsv" | "tab" => Some(FormatKind::Csv),
            "xlsx" | "xls" | "xlsm" | "ods" => Some(FormatKind::Spreadsheet),
            "docx" => Some(FormatKind::Docx),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" => {
                Some(FormatKind::Image)
            }
            "txt" | "text" | "log" | "md" | "markdown" | "rst" | "adoc" | "nfo" | "json"
            | "jsonc" | "jsonl" | "ndjson" | "xml" | "plist" | "ini" | "cfg" | "conf" | "toml"
            | "yaml" | "yml" | "env" | "properties" | "reg" | "rs" | "ts" | "tsx" | "js"
            | "jsx" | "mjs" | "cjs" | "py" | "pyw" | "c" | "h" | "cpp" | "cxx" | "cc" | "hpp"
            | "hh" | "cs" | "java" | "kt" | "kts" | "go" | "rb" | "php" | "swift" | "scala"
            | "lua" | "zig" | "sql" | "sh" | "bash" | "zsh" | "ps1" | "psm1" | "bat" | "cmd"
            | "html" | "htm" | "css" | "scss" | "less" | "vue" | "svelte" | "cmake"
            | "dockerfile" | "makefile" | "gitignore" | "gitattributes" | "editorconfig"
            | "lock" | "diff" | "patch" => Some(FormatKind::Text),
            _ => None,
        };
    }

    // Extensionless common text files (README, LICENSE, Makefile, Dockerfile, .gitignore, etc.)
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        let lower = name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "readme"
                | "license"
                | "licence"
                | "changelog"
                | "makefile"
                | "dockerfile"
                | "authors"
                | "notice"
                | ".gitignore"
                | ".gitattributes"
                | ".editorconfig"
                | ".env"
        ) {
            return Some(FormatKind::Text);
        }
    }

    None
}

/// Natural case-insensitive filename comparison (e.g. `file2.txt` < `file10.txt`).
fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();

    while let (Some(&ac), Some(&bc)) = (ai.peek(), bi.peek()) {
        if ac.is_ascii_digit() && bc.is_ascii_digit() {
            let mut an = String::new();
            while let Some(&c) = ai.peek() {
                if c.is_ascii_digit() {
                    an.push(c);
                    ai.next();
                } else {
                    break;
                }
            }
            let mut bn = String::new();
            while let Some(&c) = bi.peek() {
                if c.is_ascii_digit() {
                    bn.push(c);
                    bi.next();
                } else {
                    break;
                }
            }
            let a_trimmed = an.trim_start_matches('0');
            let b_trimmed = bn.trim_start_matches('0');
            let ord = a_trimmed
                .len()
                .cmp(&b_trimmed.len())
                .then_with(|| a_trimmed.cmp(b_trimmed))
                .then_with(|| an.len().cmp(&bn.len()));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            let al = ac.to_ascii_lowercase();
            let bl = bc.to_ascii_lowercase();
            let ord = al.cmp(&bl);
            if ord != Ordering::Equal {
                return ord;
            }
            ai.next();
            bi.next();
        }
    }

    ai.next().is_some().cmp(&bi.next().is_some())
}

pub fn list_folder_navigation(current: &Path, extra_extensions: &[String]) -> FolderNavInfo {
    let Some(parent) = current.parent() else {
        return FolderNavInfo {
            current_index: 0,
            total: 0,
            prev_path: None,
            next_path: None,
        };
    };

    let Ok(entries) = std::fs::read_dir(parent) else {
        return FolderNavInfo {
            current_index: 0,
            total: 0,
            prev_path: None,
            next_path: None,
        };
    };

    let mut supported: Vec<(String, PathBuf)> = entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let path = entry.path();
            let is_supported = if entry.file_type().ok()?.is_file() {
                if detect_format(&path).is_some() {
                    true
                } else if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                    let lower = ext.to_ascii_lowercase();
                    extra_extensions.iter().any(|p| p == &lower)
                } else {
                    false
                }
            } else {
                false
            };

            if is_supported {
                let name = entry.file_name().to_string_lossy().into_owned();
                Some((name, path))
            } else {
                None
            }
        })
        .collect();

    supported.sort_by(|a, b| natural_cmp(&a.0, &b.0));

    let current_name = current
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();

    let total = supported.len();
    if let Some(idx) = supported
        .iter()
        .position(|(name, _)| name.to_ascii_lowercase() == current_name)
    {
        let prev_path = if idx > 0 {
            Some(supported[idx - 1].1.to_string_lossy().into_owned())
        } else {
            None
        };
        let next_path = if idx + 1 < total {
            Some(supported[idx + 1].1.to_string_lossy().into_owned())
        } else {
            None
        };

        FolderNavInfo {
            current_index: idx + 1,
            total,
            prev_path,
            next_path,
        }
    } else {
        FolderNavInfo {
            current_index: 0,
            total,
            prev_path: None,
            next_path: None,
        }
    }
}

/// Opens a file using Windows ShellExecuteW without invoking cmd.exe.
#[cfg(windows)]
pub fn shell_open_default(path: &Path) -> Result<(), ViewerError> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut core::ffi::c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }

    fn to_wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    const SW_SHOWNORMAL: i32 = 1;
    let wide_path = to_wide(path.as_os_str());
    let wide_open = to_wide(OsStr::new("open"));

    let rc = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            wide_open.as_ptr(),
            wide_path.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };

    if rc <= 32 {
        // Fallback to Windows "Open with..." dialog if no default handler is associated
        let wide_openas = to_wide(OsStr::new("openas"));
        let rc2 = unsafe {
            ShellExecuteW(
                ptr::null_mut(),
                wide_openas.as_ptr(),
                wide_path.as_ptr(),
                ptr::null(),
                ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if rc2 <= 32 {
            return Err(ViewerError::custom(
                "io_error",
                "Could not open with default app",
                format!("Windows ShellExecuteW returned error code {}.", rc2),
            ));
        }
    }

    Ok(())
}

#[cfg(not(windows))]
pub fn shell_open_default(_path: &Path) -> Result<(), ViewerError> {
    Err(ViewerError::custom(
        "io_error",
        "Not supported on this OS",
        "Glint targets Windows 10/11.",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn readonly_opener_allows_readonly_and_detects_exclusive_lock() {
        let dir = std::env::temp_dir().join(format!("glint_test_ro_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file_path = dir.join("sample.txt");

        {
            let mut f = File::create(&file_path).unwrap();
            f.write_all(b"read only check").unwrap();
        }

        // Open via Glint read-only opener
        let ro = open_readonly(&file_path).expect("should open readonly");
        drop(ro);

        // Hold an exclusive lock on Windows (share_mode = 0) and confirm clean ViewerError::locked
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _exclusive = OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(0)
                .open(&file_path)
                .unwrap();

            let err = open_readonly(&file_path).expect_err("must report locked");
            assert_eq!(err.kind, "locked");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn natural_sorting_orders_numbers_properly() {
        let mut names = vec!["img10.png", "img2.png", "img1.png", "IMG20.PNG"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, vec!["img1.png", "img2.png", "img10.png", "IMG20.PNG"]);
    }
}
