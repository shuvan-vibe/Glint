use crate::error::ViewerError;
use crate::fs_readonly;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const MAX_MANIFEST_BYTES: u64 = 1024 * 1024; // 1 MB
const MAX_RENDERER_ENTRY_BYTES: u64 = 5 * 1024 * 1024; // 5 MB
const MAX_RENDERER_INPUT_BYTES: u64 = 50 * 1024 * 1024; // 50 MB
const MAX_CAPTURED_OUTPUT_BYTES: u64 = 64 * 1024; // 64 KB
const CONVERTER_TIMEOUT: Duration = Duration::from_secs(60);
const CONVERTER_POLL_INTERVAL: Duration = Duration::from_millis(50);

static CONV_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Deserialize)]
pub struct PluginManifest {
    pub name: String,
    pub version: String,
    pub extensions: Vec<String>,
    #[serde(rename = "type")]
    pub plugin_type: String,
    pub entry: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub plugin_type: String,
    pub extensions: Vec<String>,
    pub entry: String,
    pub status: String,
    pub error: Option<String>,
    pub dir: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginsOverview {
    pub plugins_dir: String,
    pub plugins: Vec<PluginInfo>,
}

#[derive(Debug, Clone)]
pub struct LoadedPlugin {
    pub info: PluginInfo,
    pub dir_path: PathBuf,
    pub entry_path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct PluginRegistry {
    plugins_dir: PathBuf,
    all_info: Vec<PluginInfo>,
    active: Vec<LoadedPlugin>,
}

fn normalize_extension(ext: &str) -> String {
    ext.trim().trim_start_matches('.').to_ascii_lowercase()
}

fn discover_plugins_dir() -> PathBuf {
    let exe_plugins = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("plugins")));

    if let Some(ref dir) = exe_plugins {
        if dir.is_dir() {
            return dir.clone();
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        let cwd_plugins = cwd.join("plugins");
        if cwd_plugins.is_dir() {
            return cwd_plugins;
        }
        if let Some(parent) = cwd.parent() {
            let parent_plugins = parent.join("plugins");
            if parent_plugins.is_dir() {
                return parent_plugins;
            }
        }
    }

    exe_plugins.unwrap_or_else(|| PathBuf::from("plugins"))
}

fn make_error_info(
    id: String,
    name: String,
    version: String,
    plugin_type: String,
    extensions: Vec<String>,
    entry: String,
    dir: &Path,
    reason: impl Into<String>,
) -> PluginInfo {
    PluginInfo {
        id,
        name,
        version,
        plugin_type,
        extensions,
        entry,
        status: "error".to_string(),
        error: Some(reason.into()),
        dir: dir.to_string_lossy().into_owned(),
    }
}

fn validate_entry_path(plugin_dir: &Path, entry: &str) -> Result<PathBuf, String> {
    let trimmed = entry.trim();
    if trimmed.is_empty() {
        return Err("Manifest field 'entry' must not be empty.".to_string());
    }

    let rel = Path::new(trimmed);
    if rel.is_absolute() {
        return Err("Manifest field 'entry' must be a relative path.".to_string());
    }

    for comp in rel.components() {
        match comp {
            Component::ParentDir => {
                return Err("Manifest field 'entry' must not contain '..' path traversal.".to_string());
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err("Manifest field 'entry' must be a relative path inside the plugin directory.".to_string());
            }
            Component::CurDir | Component::Normal(_) => {}
        }
    }

    let candidate = plugin_dir.join(rel);
    if !candidate.is_file() {
        return Err(format!("Entry file '{}' does not exist.", trimmed));
    }

    // Defense-in-depth against symlinks escaping the plugin directory
    if let (Ok(canon_dir), Ok(canon_entry)) =
        (std::fs::canonicalize(plugin_dir), std::fs::canonicalize(&candidate))
    {
        if !canon_entry.starts_with(&canon_dir) {
            return Err("Manifest field 'entry' resolves outside the plugin directory.".to_string());
        }
        return Ok(canon_entry);
    }

    Ok(candidate)
}

fn load_plugin_from_subdir(plugin_dir: &Path) -> Option<Result<LoadedPlugin, PluginInfo>> {
    let manifest_path = plugin_dir.join("plugin.json");
    if !manifest_path.exists() {
        return None;
    }

    let id = plugin_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "unknown".to_string());

    let meta = match std::fs::metadata(&manifest_path) {
        Ok(m) => m,
        Err(e) => {
            return Some(Err(make_error_info(
                id.clone(),
                id,
                String::new(),
                String::new(),
                Vec::new(),
                String::new(),
                plugin_dir,
                format!("Could not read plugin.json: {}", e),
            )));
        }
    };

    if meta.len() > MAX_MANIFEST_BYTES {
        return Some(Err(make_error_info(
            id.clone(),
            id,
            String::new(),
            String::new(),
            Vec::new(),
            String::new(),
            plugin_dir,
            "plugin.json exceeds the 1 MB size limit.",
        )));
    }

    let raw = match std::fs::read_to_string(&manifest_path) {
        Ok(s) => s,
        Err(e) => {
            return Some(Err(make_error_info(
                id.clone(),
                id,
                String::new(),
                String::new(),
                Vec::new(),
                String::new(),
                plugin_dir,
                format!("Could not read plugin.json: {}", e),
            )));
        }
    };

    let manifest: PluginManifest = match serde_json::from_str(&raw) {
        Ok(m) => m,
        Err(e) => {
            return Some(Err(make_error_info(
                id.clone(),
                id,
                String::new(),
                String::new(),
                Vec::new(),
                String::new(),
                plugin_dir,
                format!("Invalid plugin.json: {}", e),
            )));
        }
    };

    let name_trimmed = manifest.name.trim().to_string();
    let display_name = if name_trimmed.is_empty() {
        id.clone()
    } else {
        name_trimmed.clone()
    };
    let version = manifest.version.trim().to_string();
    let plugin_type = manifest.plugin_type.trim().to_ascii_lowercase();
    let entry = manifest.entry.trim().to_string();

    let mut seen_exts = HashSet::new();
    let mut normalized_exts = Vec::new();
    for raw_ext in &manifest.extensions {
        let ext = normalize_extension(raw_ext);
        if !ext.is_empty() && seen_exts.insert(ext.clone()) {
            normalized_exts.push(ext);
        }
    }

    if name_trimmed.is_empty() {
        return Some(Err(make_error_info(
            id,
            display_name,
            version,
            plugin_type,
            normalized_exts,
            entry,
            plugin_dir,
            "Manifest field 'name' must not be empty.",
        )));
    }

    if version.is_empty() {
        return Some(Err(make_error_info(
            id,
            display_name,
            version,
            plugin_type,
            normalized_exts,
            entry,
            plugin_dir,
            "Manifest field 'version' must not be empty.",
        )));
    }

    if normalized_exts.is_empty() {
        return Some(Err(make_error_info(
            id,
            display_name,
            version,
            plugin_type,
            normalized_exts,
            entry,
            plugin_dir,
            "Manifest field 'extensions' must contain at least one valid extension.",
        )));
    }

    if plugin_type != "converter" && plugin_type != "renderer" {
        return Some(Err(make_error_info(
            id,
            display_name,
            version,
            plugin_type,
            normalized_exts,
            entry,
            plugin_dir,
            "Manifest field 'type' must be either 'converter' or 'renderer'.",
        )));
    }

    let entry_path = match validate_entry_path(plugin_dir, &entry) {
        Ok(p) => p,
        Err(reason) => {
            return Some(Err(make_error_info(
                id,
                display_name,
                version,
                plugin_type,
                normalized_exts,
                entry,
                plugin_dir,
                reason,
            )));
        }
    };

    let info = PluginInfo {
        id,
        name: display_name,
        version,
        plugin_type,
        extensions: normalized_exts,
        entry,
        status: "active".to_string(),
        error: None,
        dir: plugin_dir.to_string_lossy().into_owned(),
    };

    Some(Ok(LoadedPlugin {
        info,
        dir_path: plugin_dir.to_path_buf(),
        entry_path,
    }))
}

impl PluginRegistry {
    pub fn load() -> Self {
        let dir = discover_plugins_dir();
        Self::load_from_dir(dir)
    }

    pub fn load_from_dir(dir: PathBuf) -> Self {
        let mut all_info = Vec::new();
        let mut active = Vec::new();

        if let Ok(entries) = std::fs::read_dir(&dir) {
            let mut subdirs: Vec<PathBuf> = entries
                .filter_map(|e| e.ok())
                .filter_map(|e| {
                    let path = e.path();
                    if path.is_dir() {
                        Some(path)
                    } else {
                        None
                    }
                })
                .collect();

            subdirs.sort_by(|a, b| {
                let an = a
                    .file_name()
                    .map(|n| n.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                let bn = b
                    .file_name()
                    .map(|n| n.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                an.cmp(&bn)
            });

            for subdir in subdirs {
                match load_plugin_from_subdir(&subdir) {
                    Some(Ok(loaded)) => {
                        all_info.push(loaded.info.clone());
                        active.push(loaded);
                    }
                    Some(Err(err_info)) => {
                        all_info.push(err_info);
                    }
                    None => {}
                }
            }
        }

        Self {
            plugins_dir: dir,
            all_info,
            active,
        }
    }

    pub fn overview(&self) -> PluginsOverview {
        PluginsOverview {
            plugins_dir: self.plugins_dir.to_string_lossy().into_owned(),
            plugins: self.all_info.clone(),
        }
    }

    pub fn active_extensions(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut exts = Vec::new();
        for plugin in &self.active {
            for ext in &plugin.info.extensions {
                if seen.insert(ext.clone()) {
                    exts.push(ext.clone());
                }
            }
        }
        exts
    }

    pub fn find_for_extension(&self, ext: &str) -> Option<&LoadedPlugin> {
        let norm = normalize_extension(ext);
        if norm.is_empty() {
            return None;
        }
        self.active
            .iter()
            .find(|p| p.info.extensions.iter().any(|e| e == &norm))
    }
}

fn plugin_error_for_file(
    input_path: &Path,
    kind: &str,
    title: impl Into<String>,
    message: impl Into<String>,
) -> ViewerError {
    let mut err = ViewerError::custom(kind, title, message);
    err.file_name = input_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .or_else(|| Some(input_path.to_string_lossy().into_owned()));
    err.file_size = std::fs::metadata(input_path).ok().map(|m| m.len());
    err.file_type = input_path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .or_else(|| Some("No extension".to_string()));
    err.can_open_default = true;
    err
}

fn glint_temp_root() -> PathBuf {
    std::env::temp_dir().join("glint")
}

fn spawn_pipe_drain<R: Read + Send + 'static>(pipe: Option<R>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(reader) = pipe {
            let _ = reader.take(MAX_CAPTURED_OUTPUT_BYTES).read_to_end(&mut buf);
        }
        buf
    })
}

fn find_converted_pdf(temp_dir: &Path, input_path: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(temp_dir).ok()?;
    let mut pdfs: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("pdf"))
                    .unwrap_or(false)
        })
        .collect();

    if pdfs.is_empty() {
        return None;
    }

    pdfs.sort_by(|a, b| {
        let an = a
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let bn = b
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        an.cmp(&bn)
    });

    if let Some(stem) = input_path.file_stem().and_then(|s| s.to_str()) {
        let preferred = format!("{}.pdf", stem).to_ascii_lowercase();
        if let Some(matched) = pdfs.iter().find(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase() == preferred)
                .unwrap_or(false)
        }) {
            return Some(matched.clone());
        }
    }

    pdfs.into_iter().next()
}

pub fn run_converter_plugin(
    plugin: &LoadedPlugin,
    input_path: &Path,
) -> Result<(PathBuf, PathBuf), ViewerError> {
    if plugin.info.plugin_type != "converter" {
        return Err(plugin_error_for_file(
            input_path,
            "plugin_error",
            format!("{} is not a converter plugin", plugin.info.name),
            "Attempted to execute a non-converter plugin as a converter.",
        ));
    }

    let counter = CONV_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp_dir = glint_temp_root().join(format!("conv-{}-{}", std::process::id(), counter));

    if let Err(e) = std::fs::create_dir_all(&temp_dir) {
        return Err(plugin_error_for_file(
            input_path,
            "plugin_error",
            format!("{} could not start", plugin.info.name),
            format!("Failed to create temporary conversion directory: {}", e),
        ));
    }

    let mut cmd = Command::new(&plugin.entry_path);
    cmd.arg(input_path)
        .arg(&temp_dir)
        .current_dir(&plugin.dir_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            cleanup_temp_dir(&temp_dir);
            return Err(plugin_error_for_file(
                input_path,
                "plugin_error",
                format!("{} could not convert file", plugin.info.name),
                format!("Failed to launch plugin executable: {}", e),
            ));
        }
    };

    let stdout_handle = spawn_pipe_drain(child.stdout.take());
    let stderr_handle = spawn_pipe_drain(child.stderr.take());

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if start.elapsed() >= CONVERTER_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_handle.join();
                    let _ = stderr_handle.join();
                    cleanup_temp_dir(&temp_dir);
                    return Err(plugin_error_for_file(
                        input_path,
                        "plugin_error",
                        format!("{} could not convert file", plugin.info.name),
                        format!(
                            "Conversion timed out after {} seconds.",
                            CONVERTER_TIMEOUT.as_secs()
                        ),
                    ));
                }
                std::thread::sleep(CONVERTER_POLL_INTERVAL);
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                cleanup_temp_dir(&temp_dir);
                return Err(plugin_error_for_file(
                    input_path,
                    "plugin_error",
                    format!("{} could not convert file", plugin.info.name),
                    format!("Failed while waiting for plugin process: {}", e),
                ));
            }
        }
    };

    let stdout_bytes = stdout_handle.join().unwrap_or_default();
    let stderr_bytes = stderr_handle.join().unwrap_or_default();

    if !status.success() {
        cleanup_temp_dir(&temp_dir);
        let stderr_text = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
        let stdout_text = String::from_utf8_lossy(&stdout_bytes).trim().to_string();
        let detail = if !stderr_text.is_empty() {
            stderr_text
        } else if !stdout_text.is_empty() {
            stdout_text
        } else {
            match status.code() {
                Some(code) => format!("Plugin exited with status code {}.", code),
                None => "Plugin terminated unexpectedly.".to_string(),
            }
        };

        return Err(plugin_error_for_file(
            input_path,
            "plugin_error",
            format!("{} could not convert file", plugin.info.name),
            detail,
        ));
    }

    match find_converted_pdf(&temp_dir, input_path) {
        Some(pdf_path) => Ok((pdf_path, temp_dir)),
        None => {
            cleanup_temp_dir(&temp_dir);
            Err(ViewerError::corrupt(
                input_path,
                format!(
                    "{} completed without producing a PDF output file.",
                    plugin.info.name
                ),
            ))
        }
    }
}

pub fn read_renderer_entry(
    plugin: &LoadedPlugin,
    input_path: &Path,
) -> Result<(String, Vec<u8>), ViewerError> {
    if plugin.info.plugin_type != "renderer" {
        return Err(plugin_error_for_file(
            input_path,
            "plugin_error",
            format!("{} is not a renderer plugin", plugin.info.name),
            "Attempted to load a non-renderer plugin as a renderer.",
        ));
    }

    let entry_meta = std::fs::metadata(&plugin.entry_path).map_err(|e| {
        plugin_error_for_file(
            input_path,
            "plugin_error",
            format!("{} could not be loaded", plugin.info.name),
            format!("Could not read plugin entry file: {}", e),
        )
    })?;

    if entry_meta.len() > MAX_RENDERER_ENTRY_BYTES {
        return Err(plugin_error_for_file(
            input_path,
            "plugin_error",
            format!("{} could not be loaded", plugin.info.name),
            "Plugin entry file exceeds the 5 MB size limit.",
        ));
    }

    let entry_file = std::fs::File::open(&plugin.entry_path).map_err(|e| {
        plugin_error_for_file(
            input_path,
            "plugin_error",
            format!("{} could not be loaded", plugin.info.name),
            format!("Could not open plugin entry file: {}", e),
        )
    })?;

    let mut entry_bytes = Vec::new();
    entry_file
        .take(MAX_RENDERER_ENTRY_BYTES + 1)
        .read_to_end(&mut entry_bytes)
        .map_err(|e| {
            plugin_error_for_file(
                input_path,
                "plugin_error",
                format!("{} could not be loaded", plugin.info.name),
                format!("Could not read plugin entry file: {}", e),
            )
        })?;

    if entry_bytes.len() as u64 > MAX_RENDERER_ENTRY_BYTES {
        return Err(plugin_error_for_file(
            input_path,
            "plugin_error",
            format!("{} could not be loaded", plugin.info.name),
            "Plugin entry file exceeds the 5 MB size limit.",
        ));
    }

    let entry_source = String::from_utf8(entry_bytes).map_err(|_| {
        plugin_error_for_file(
            input_path,
            "plugin_error",
            format!("{} could not be loaded", plugin.info.name),
            "Plugin entry file is not valid UTF-8.",
        )
    })?;

    let user_file = fs_readonly::open_readonly(input_path)?;
    if let Ok(meta) = user_file.metadata() {
        if meta.len() > MAX_RENDERER_INPUT_BYTES {
            return Err(ViewerError::too_large(
                input_path,
                50,
                "This file exceeds the 50 MB limit for plugin renderers.",
            ));
        }
    }

    let mut input_bytes = Vec::new();
    user_file
        .take(MAX_RENDERER_INPUT_BYTES + 1)
        .read_to_end(&mut input_bytes)
        .map_err(|e| ViewerError::from_io(input_path, &e))?;

    if input_bytes.len() as u64 > MAX_RENDERER_INPUT_BYTES {
        return Err(ViewerError::too_large(
            input_path,
            50,
            "This file exceeds the 50 MB limit for plugin renderers.",
        ));
    }

    Ok((entry_source, input_bytes))
}

/// Safely removes `dir` ONLY if it is strictly inside `std::env::temp_dir().join("glint")`.
pub fn cleanup_temp_dir(dir: &Path) {
    if !dir.exists() {
        return;
    }

    let root = glint_temp_root();
    let Ok(canon_root) = std::fs::canonicalize(&root) else {
        return;
    };
    let Ok(canon_dir) = std::fs::canonicalize(dir) else {
        return;
    };

    if canon_dir != canon_root && canon_dir.starts_with(&canon_root) {
        let _ = std::fs::remove_dir_all(&canon_dir);
    }
}

/// Best-effort startup cleanup of leftover `glint/conv-*` temp dirs from previous PIDs.
pub fn cleanup_stale_temp_dirs() {
    let root = glint_temp_root();
    let Ok(entries) = std::fs::read_dir(&root) else {
        return;
    };

    let current_pid = std::process::id();
    for entry in entries.filter_map(|e| e.ok()) {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }

        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        let Some(rest) = name_str.strip_prefix("conv-") else {
            continue;
        };
        let Some(pid_str) = rest.split('-').next() else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };

        if pid != current_pid {
            cleanup_temp_dir(&entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn make_test_dir(tag: &str) -> PathBuf {
        let id = CONV_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "glint_plugins_test_{}_{}_{}",
            tag,
            std::process::id(),
            id
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_text(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(content.as_bytes()).unwrap();
    }

    #[test]
    fn discovers_valid_converter_plugin_and_normalizes_extensions() {
        let root = make_test_dir("valid_conv");
        let plugin_dir = root.join("cad-converter");
        write_text(&plugin_dir.join("convert.exe"), "stub");
        write_text(
            &plugin_dir.join("plugin.json"),
            r#"{
                "name": "CAD Converter",
                "version": "1.2.0",
                "extensions": [".STEP", "dwg", " .DWG ", "igs"],
                "type": "converter",
                "entry": "convert.exe"
            }"#,
        );

        let registry = PluginRegistry::load_from_dir(root.clone());
        let overview = registry.overview();
        assert_eq!(overview.plugins.len(), 1);
        assert_eq!(overview.plugins[0].status, "active");
        assert_eq!(overview.plugins[0].error, None);
        assert_eq!(overview.plugins[0].name, "CAD Converter");
        assert_eq!(overview.plugins[0].extensions, vec!["step", "dwg", "igs"]);

        assert_eq!(registry.active_extensions(), vec!["step", "dwg", "igs"]);
        assert!(registry.find_for_extension(".STEP").is_some());
        assert!(registry.find_for_extension("dwg").is_some());
        assert!(registry.find_for_extension("unknown").is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn broken_manifests_fail_safely_without_blocking_valid_siblings() {
        let root = make_test_dir("mixed_plugins");

        // 1. Broken JSON
        write_text(&root.join("a-broken-json").join("plugin.json"), "{ not valid json");

        // 2. Missing entry file
        write_text(
            &root.join("b-missing-entry").join("plugin.json"),
            r#"{
                "name": "Missing Entry",
                "version": "1.0.0",
                "extensions": ["foo"],
                "type": "converter",
                "entry": "does-not-exist.exe"
            }"#,
        );

        // 3. Path traversal in entry
        write_text(&root.join("escape.exe"), "outside");
        write_text(
            &root.join("c-traversal").join("plugin.json"),
            r#"{
                "name": "Traversal Attempt",
                "version": "1.0.0",
                "extensions": ["bar"],
                "type": "renderer",
                "entry": "../escape.exe"
            }"#,
        );

        // 4. Valid sibling plugin
        let valid_dir = root.join("d-valid-renderer");
        write_text(&valid_dir.join("index.html"), "<html></html>");
        write_text(
            &valid_dir.join("plugin.json"),
            r#"{
                "name": "Valid Renderer",
                "version": "0.1.0",
                "extensions": [".stl"],
                "type": "renderer",
                "entry": "index.html"
            }"#,
        );

        let registry = PluginRegistry::load_from_dir(root.clone());
        let overview = registry.overview();
        assert_eq!(overview.plugins.len(), 4);

        let broken_json = overview.plugins.iter().find(|p| p.id == "a-broken-json").unwrap();
        assert_eq!(broken_json.status, "error");
        assert!(broken_json.error.is_some());

        let missing_entry = overview.plugins.iter().find(|p| p.id == "b-missing-entry").unwrap();
        assert_eq!(missing_entry.status, "error");
        assert!(missing_entry.error.as_deref().unwrap_or("").contains("does not exist"));

        let traversal = overview.plugins.iter().find(|p| p.id == "c-traversal").unwrap();
        assert_eq!(traversal.status, "error");
        assert!(traversal.error.as_deref().unwrap_or("").contains(".."));

        let valid = overview.plugins.iter().find(|p| p.id == "d-valid-renderer").unwrap();
        assert_eq!(valid.status, "active");
        assert_eq!(valid.error, None);

        assert_eq!(registry.active_extensions(), vec!["stl"]);
        assert!(registry.find_for_extension("stl").is_some());
        assert!(registry.find_for_extension("foo").is_none());
        assert!(registry.find_for_extension("bar").is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cleanup_temp_dir_only_deletes_inside_glint_temp_root() {
        // Inside %TEMP%\glint -> must delete
        let id = CONV_COUNTER.fetch_add(1, Ordering::Relaxed);
        let inside = glint_temp_root().join(format!("conv-test-{}-{}", std::process::id(), id));
        std::fs::create_dir_all(&inside).unwrap();
        write_text(&inside.join("out.pdf"), "%PDF-1.4");
        assert!(inside.exists());

        cleanup_temp_dir(&inside);
        assert!(!inside.exists(), "dir inside %TEMP%\\glint should be deleted");

        // Outside %TEMP%\glint -> must NOT delete
        let outside = make_test_dir("outside_cleanup");
        write_text(&outside.join("keep.txt"), "do not delete");
        assert!(outside.exists());

        cleanup_temp_dir(&outside);
        assert!(outside.exists(), "dir outside %TEMP%\\glint must not be deleted");
        assert!(outside.join("keep.txt").exists());

        // Cleanup test artifact manually
        let _ = std::fs::remove_dir_all(&outside);
    }
}
