use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const NOT_FOUND_MESSAGE: &str = "LibreOffice is not installed or could not be found. Install LibreOffice (https://www.libreoffice.org) to preview .doc, .ppt, .pptx, .odt, .odp, and .rtf files in Glint.";

fn main() -> ExitCode {
    let args: Vec<PathBuf> = env::args_os().skip(1).map(PathBuf::from).collect();
    if args.len() != 2 {
        eprintln!("Usage: libreoffice-convert.exe <input_file> <output_dir>");
        return ExitCode::from(1);
    }

    let input_file = &args[0];
    let output_dir = &args[1];

    if !input_file.is_file() {
        eprintln!("Input file does not exist: {}", input_file.display());
        return ExitCode::from(1);
    }

    let soffice = match find_soffice() {
        Some(path) => path,
        None => {
            eprintln!("{NOT_FOUND_MESSAGE}");
            return ExitCode::from(2);
        }
    };

    if let Err(err) = fs::create_dir_all(output_dir) {
        eprintln!(
            "Failed to create output directory {}: {err}",
            output_dir.display()
        );
        return ExitCode::from(1);
    }

    let abs_output_dir = make_absolute(output_dir);
    let profile_dir = abs_output_dir.join("_lo_profile");
    if let Err(err) = fs::create_dir_all(&profile_dir) {
        eprintln!(
            "Failed to create temporary LibreOffice profile directory {}: {err}",
            profile_dir.display()
        );
        return ExitCode::from(1);
    }

    let user_install_arg = format!("-env:UserInstallation={}", to_file_uri(&profile_dir));

    let mut cmd = Command::new(&soffice);
    cmd.arg("--headless")
        .arg("--nologo")
        .arg("--nodefault")
        .arg("--nofirststartwizard")
        .arg("--nolockcheck")
        .arg("--norestore")
        .arg(&user_install_arg)
        .arg("--convert-to")
        .arg("pdf")
        .arg("--outdir")
        .arg(&abs_output_dir)
        .arg(input_file);

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = cmd.output();

    // Always clean up the temporary profile directory after conversion completes.
    let _ = fs::remove_dir_all(&profile_dir);

    let output = match output {
        Ok(out) => out,
        Err(err) => {
            eprintln!("Failed to launch LibreOffice ({}): {err}", soffice.display());
            return ExitCode::from(1);
        }
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if stderr.is_empty() {
            eprintln!(
                "LibreOffice conversion failed with exit status: {}",
                output.status
            );
        } else {
            eprintln!("LibreOffice conversion failed: {stderr}");
        }
        return ExitCode::from(1);
    }

    if !has_pdf_output(&abs_output_dir) {
        eprintln!(
            "LibreOffice finished without producing a PDF in {}",
            abs_output_dir.display()
        );
        return ExitCode::from(1);
    }

    ExitCode::SUCCESS
}

/// Auto-detect LibreOffice `soffice.exe` in order:
/// 1. Windows Registry (`HKLM\SOFTWARE\LibreOffice\UNO\InstallPath`,
///    `HKLM\SOFTWARE\WOW6432Node\LibreOffice\UNO\InstallPath`,
///    `HKCU\SOFTWARE\LibreOffice\UNO\InstallPath`)
/// 2. Standard Windows install paths
/// 3. `PATH` environment variable (`soffice.exe` / `soffice.com`)
fn find_soffice() -> Option<PathBuf> {
    for candidate in registry_candidates() {
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    let local_app_data = env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let program_files = env::var_os("ProgramFiles").map(PathBuf::from);
    for candidate in standard_install_candidates(local_app_data.as_deref(), program_files.as_deref())
    {
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    if let Some(path_var) = env::var_os("PATH") {
        for candidate in path_env_candidates(&path_var) {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

/// Expand a raw registry install path into candidate `soffice.exe` paths.
fn resolve_install_path_candidates(raw: &str) -> Vec<PathBuf> {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let base = PathBuf::from(trimmed);
    let is_soffice_exe = base
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.eq_ignore_ascii_case("soffice.exe"))
        .unwrap_or(false);

    if is_soffice_exe {
        vec![base]
    } else {
        vec![
            base.join("soffice.exe"),
            base.join("program").join("soffice.exe"),
        ]
    }
}

/// Generate standard Windows installation candidate paths for LibreOffice.
fn standard_install_candidates(
    local_app_data: Option<&Path>,
    program_files: Option<&Path>,
) -> Vec<PathBuf> {
    let mut candidates = vec![
        PathBuf::from(r"C:\Program Files\LibreOffice\program\soffice.exe"),
        PathBuf::from(r"C:\Program Files (x86)\LibreOffice\program\soffice.exe"),
    ];

    if let Some(lad) = local_app_data {
        let p = lad
            .join("Programs")
            .join("LibreOffice")
            .join("program")
            .join("soffice.exe");
        push_unique_case_insensitive(&mut candidates, p);
    }

    if let Some(pf) = program_files {
        let p = pf.join("LibreOffice").join("program").join("soffice.exe");
        push_unique_case_insensitive(&mut candidates, p);
    }

    candidates
}

/// Generate `soffice.exe` and `soffice.com` candidates from a `PATH` environment value.
fn path_env_candidates(path_var: &OsStr) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    for dir in env::split_paths(path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        push_unique_case_insensitive(&mut candidates, dir.join("soffice.exe"));
        push_unique_case_insensitive(&mut candidates, dir.join("soffice.com"));
    }
    candidates
}

fn push_unique_case_insensitive(list: &mut Vec<PathBuf>, candidate: PathBuf) {
    let cand_lower = candidate.to_string_lossy().to_ascii_lowercase();
    if !list
        .iter()
        .any(|existing| existing.to_string_lossy().to_ascii_lowercase() == cand_lower)
    {
        list.push(candidate);
    }
}

fn make_absolute(path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return strip_verbatim_prefix(&canon);
    }
    if path.is_absolute() {
        return strip_verbatim_prefix(path);
    }
    match env::current_dir() {
        Ok(cwd) => strip_verbatim_prefix(&cwd.join(path)),
        Err(_) => path.to_path_buf(),
    }
}

fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

/// Convert a local filesystem path into a percent-encoded `file:///...` URI
/// suitable for LibreOffice's `-env:UserInstallation=...` argument.
fn to_file_uri(path: &Path) -> String {
    let cleaned = strip_verbatim_prefix(path);
    let raw = cleaned.to_string_lossy();
    let normalized = raw.replace('\\', "/");
    let trimmed = normalized.trim_start_matches('/');

    let mut uri = String::with_capacity("file:///".len() + trimmed.len() + 16);
    uri.push_str("file:///");

    for &byte in trimmed.as_bytes() {
        if is_uri_path_unreserved(byte) {
            uri.push(byte as char);
        } else {
            uri.push('%');
            uri.push(hex_digit(byte >> 4));
            uri.push(hex_digit(byte & 0x0F));
        }
    }

    uri
}

fn is_uri_path_unreserved(b: u8) -> bool {
    matches!(
        b,
        b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'~'
            | b'/'
            | b':'
    )
}

fn hex_digit(nibble: u8) -> char {
    match nibble {
        0..=9 => (b'0' + nibble) as char,
        10..=15 => (b'A' + (nibble - 10)) as char,
        _ => '0',
    }
}

fn has_pdf_output(output_dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(output_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                if ext.eq_ignore_ascii_case("pdf") {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(windows)]
fn registry_candidates() -> Vec<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    type HKEY = isize;
    const HKEY_CURRENT_USER: HKEY = 0x8000_0001u32 as i32 as isize;
    const HKEY_LOCAL_MACHINE: HKEY = 0x8000_0002u32 as i32 as isize;
    const RRF_RT_REG_SZ: u32 = 0x0000_0002;
    const RRF_RT_REG_EXPAND_SZ: u32 = 0x0000_0004;
    const ERROR_SUCCESS: i32 = 0;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            hkey: HKEY,
            lp_sub_key: *const u16,
            lp_value: *const u16,
            dw_flags: u32,
            pdw_type: *mut u32,
            pv_data: *mut u8,
            pcb_data: *mut u32,
        ) -> i32;
    }

    fn read_default_string(root: HKEY, subkey: &str) -> Option<String> {
        let wide_subkey: Vec<u16> = OsStr::new(subkey)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
        let mut cb_data: u32 = 0;

        let status = unsafe {
            RegGetValueW(
                root,
                wide_subkey.as_ptr(),
                std::ptr::null(),
                flags,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut cb_data,
            )
        };
        if status != ERROR_SUCCESS || cb_data < 2 {
            return None;
        }

        let mut buf: Vec<u16> = vec![0; (cb_data as usize + 1) / 2];
        let status = unsafe {
            RegGetValueW(
                root,
                wide_subkey.as_ptr(),
                std::ptr::null(),
                flags,
                std::ptr::null_mut(),
                buf.as_mut_ptr() as *mut u8,
                &mut cb_data,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }

        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let os_str = OsString::from_wide(&buf[..len]);
        Some(os_str.to_string_lossy().into_owned())
    }

    let queries = [
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\LibreOffice\UNO\InstallPath"),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\LibreOffice\UNO\InstallPath",
        ),
        (HKEY_CURRENT_USER, r"SOFTWARE\LibreOffice\UNO\InstallPath"),
    ];

    let mut candidates = Vec::new();
    for (root, subkey) in queries {
        if let Some(raw) = read_default_string(root, subkey) {
            for path in resolve_install_path_candidates(&raw) {
                push_unique_case_insensitive(&mut candidates, path);
            }
        }
    }
    candidates
}

#[cfg(not(windows))]
fn registry_candidates() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_file_uri_encodes_windows_backslashes_and_spaces() {
        let path = Path::new(r"C:\Users\Jane Doe\AppData\Local\Temp\out\_lo_profile");
        assert_eq!(
            to_file_uri(path),
            "file:///C:/Users/Jane%20Doe/AppData/Local/Temp/out/_lo_profile"
        );
    }

    #[test]
    fn to_file_uri_strips_verbatim_prefix_and_encodes_special_chars() {
        let path = Path::new(r"\\?\C:\Temp\100% #1 [draft]\_lo_profile");
        assert_eq!(
            to_file_uri(path),
            "file:///C:/Temp/100%25%20%231%20%5Bdraft%5D/_lo_profile"
        );
    }

    #[test]
    fn to_file_uri_handles_forward_slashes() {
        let path = Path::new("D:/work/my folder/_lo_profile");
        assert_eq!(to_file_uri(path), "file:///D:/work/my%20folder/_lo_profile");
    }

    #[test]
    fn standard_install_candidates_includes_defaults_and_env_paths() {
        let local_app_data = Path::new(r"C:\Users\Alice\AppData\Local");
        let custom_pf = Path::new(r"D:\Programs");

        let candidates = standard_install_candidates(Some(local_app_data), Some(custom_pf));
        assert_eq!(
            candidates,
            vec![
                PathBuf::from(r"C:\Program Files\LibreOffice\program\soffice.exe"),
                PathBuf::from(r"C:\Program Files (x86)\LibreOffice\program\soffice.exe"),
                PathBuf::from(
                    r"C:\Users\Alice\AppData\Local\Programs\LibreOffice\program\soffice.exe"
                ),
                PathBuf::from(r"D:\Programs\LibreOffice\program\soffice.exe"),
            ]
        );
    }

    #[test]
    fn standard_install_candidates_deduplicates_program_files() {
        let pf = Path::new(r"C:\Program Files");
        let candidates = standard_install_candidates(None, Some(pf));
        assert_eq!(
            candidates,
            vec![
                PathBuf::from(r"C:\Program Files\LibreOffice\program\soffice.exe"),
                PathBuf::from(r"C:\Program Files (x86)\LibreOffice\program\soffice.exe"),
            ]
        );
    }

    #[test]
    fn resolve_install_path_candidates_handles_dir_and_exe() {
        assert_eq!(
            resolve_install_path_candidates(r#" "C:\Program Files\LibreOffice\program" "#),
            vec![
                PathBuf::from(r"C:\Program Files\LibreOffice\program\soffice.exe"),
                PathBuf::from(r"C:\Program Files\LibreOffice\program\program\soffice.exe"),
            ]
        );

        assert_eq!(
            resolve_install_path_candidates(r"C:\Program Files\LibreOffice\program\soffice.exe"),
            vec![PathBuf::from(
                r"C:\Program Files\LibreOffice\program\soffice.exe"
            )]
        );

        assert!(resolve_install_path_candidates("   ").is_empty());
    }

    #[test]
    fn path_env_candidates_lists_exe_and_com() {
        let joined = env::join_paths([
            Path::new(r"C:\Tools"),
            Path::new(r"C:\Program Files\LibreOffice\program"),
        ])
        .unwrap();
        let candidates = path_env_candidates(&joined);
        assert_eq!(
            candidates,
            vec![
                PathBuf::from(r"C:\Tools\soffice.exe"),
                PathBuf::from(r"C:\Tools\soffice.com"),
                PathBuf::from(r"C:\Program Files\LibreOffice\program\soffice.exe"),
                PathBuf::from(r"C:\Program Files\LibreOffice\program\soffice.com"),
            ]
        );
    }
}
