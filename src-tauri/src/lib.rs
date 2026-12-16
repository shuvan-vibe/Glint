mod csv_format;
mod docx;
mod encoding;
mod error;
mod fs_readonly;
mod image;
mod pdf;
mod plugins;
mod spreadsheet;
mod text;

use csv_format::{CsvIndex, CsvOpenResult, CsvRowsResponse};
use docx::DocxMeta;
use error::ViewerError;
use fs_readonly::{detect_format, list_folder_navigation, shell_open_default, FolderNavInfo, FormatKind};
use image::ImageMeta;
use pdf::PdfMeta;
use plugins::{PluginRegistry, PluginsOverview};
use serde::Serialize;
use spreadsheet::{SheetRowsResponse, SpreadsheetOpenResult, SpreadsheetState};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::http::{header, Response, StatusCode};
use tauri::{AppHandle, Emitter, Manager, State};
use text::{TextIndex, TextLinesResponse, TextOpenResult};

#[derive(Debug, Clone)]
struct StreamTarget {
    token: String,
    path: PathBuf,
    mime_type: String,
    file_size: u64,
}

enum ActiveDoc {
    None,
    Csv(Arc<CsvIndex>),
    Spreadsheet(SpreadsheetState),
    Text(Arc<TextIndex>),
    Docx(PathBuf),
    PluginRenderer(PathBuf),
    Streamed,
}

struct AppState {
    next_doc_id: AtomicU64,
    initial_file: Mutex<Option<String>>,
    current_attempted_path: Mutex<Option<PathBuf>>,
    stream_target: Mutex<Option<StreamTarget>>,
    active_doc: Mutex<ActiveDoc>,
    active_temp_dir: Mutex<Option<PathBuf>>,
    plugins: Mutex<PluginRegistry>,
}

impl AppState {
    fn new(initial_file: Option<String>) -> Self {
        Self {
            next_doc_id: AtomicU64::new(1),
            initial_file: Mutex::new(initial_file),
            current_attempted_path: Mutex::new(None),
            stream_target: Mutex::new(None),
            active_doc: Mutex::new(ActiveDoc::None),
            active_temp_dir: Mutex::new(None),
            plugins: Mutex::new(PluginRegistry::load()),
        }
    }

    fn reset_active_doc(&self) {
        let mut active = self.active_doc.lock().unwrap_or_else(|e| e.into_inner());
        match &*active {
            ActiveDoc::Csv(idx) => idx.cancel(),
            ActiveDoc::Text(idx) => idx.cancel(),
            _ => {}
        }
        *active = ActiveDoc::None;
        *self.stream_target.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if let Some(temp_dir) = self
            .active_temp_dir
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            plugins::cleanup_temp_dir(&temp_dir);
        }
    }

    fn issue_token(&self, doc_id: u64) -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("g{:x}-{:x}", doc_id, nanos)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PluginRendererMeta {
    plugin_name: String,
    html_entry: String,
    file_name: String,
    file_size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum OpenPayload {
    Pdf(PdfMeta),
    Csv(CsvOpenResult),
    Spreadsheet(SpreadsheetOpenResult),
    Docx(DocxMeta),
    Text(TextOpenResult),
    Image(ImageMeta),
    PluginRenderer(PluginRendererMeta),
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OpenFileResponse {
    path: String,
    file_name: String,
    file_size: u64,
    extension: String,
    nav: FolderNavInfo,
    payload: OpenPayload,
}

#[tauri::command]
fn get_initial_file(state: State<'_, AppState>) -> Option<String> {
    state
        .initial_file
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
}

#[tauri::command]
fn open_file(
    path: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OpenFileResponse, ViewerError> {
    let pb = PathBuf::from(&path);

    // Record attempted path first so "Open with default app" works on unsupported/corrupt files
    *state
        .current_attempted_path
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(pb.clone());

    // Cancel and drop any previously active document / indexer
    state.reset_active_doc();

    // Verify file exists and is readable before dispatching
    let meta = std::fs::metadata(&pb).map_err(|e| ViewerError::from_io(&pb, &e))?;
    if meta.is_dir() {
        return Err(ViewerError::custom(
            "io_error",
            "Cannot open a folder",
            "Select an individual file to view.",
        ));
    }

    let file_size = meta.len();
    let file_name = pb
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.clone());
    let extension = pb
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let extra_exts = {
        let reg = state.plugins.lock().unwrap_or_else(|e| e.into_inner());
        reg.active_extensions()
    };

    let doc_id = state.next_doc_id.fetch_add(1, Ordering::Relaxed);
    let nav = list_folder_navigation(&pb, &extra_exts);

    let payload = if let Some(format) = detect_format(&pb) {
        match format {
            FormatKind::Pdf => {
                let token = state.issue_token(doc_id);
                let pdf_meta = pdf::open_pdf(&pb, token.clone())?;
                *state.stream_target.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(StreamTarget {
                        token,
                        path: pb.clone(),
                        mime_type: "application/pdf".into(),
                        file_size: pdf_meta.file_size,
                    });
                *state.active_doc.lock().unwrap_or_else(|e| e.into_inner()) = ActiveDoc::Streamed;
                OpenPayload::Pdf(pdf_meta)
            }
            FormatKind::Csv => {
                let (idx, csv_res) = csv_format::open_csv(&pb, doc_id, Some(app))?;
                *state.active_doc.lock().unwrap_or_else(|e| e.into_inner()) = ActiveDoc::Csv(idx);
                OpenPayload::Csv(csv_res)
            }
            FormatKind::Spreadsheet => {
                let (sheet_state, sheet_res) = spreadsheet::open_spreadsheet(&pb, doc_id)?;
                *state.active_doc.lock().unwrap_or_else(|e| e.into_inner()) =
                    ActiveDoc::Spreadsheet(sheet_state);
                OpenPayload::Spreadsheet(sheet_res)
            }
            FormatKind::Docx => {
                let docx_meta = docx::validate_docx(&pb)?;
                *state.active_doc.lock().unwrap_or_else(|e| e.into_inner()) =
                    ActiveDoc::Docx(pb.clone());
                OpenPayload::Docx(docx_meta)
            }
            FormatKind::Text => {
                let (idx, text_res) = text::open_text(&pb, doc_id, Some(app))?;
                *state.active_doc.lock().unwrap_or_else(|e| e.into_inner()) = ActiveDoc::Text(idx);
                OpenPayload::Text(text_res)
            }
            FormatKind::Image => {
                let token = state.issue_token(doc_id);
                let img_meta = image::open_image(&pb, token.clone())?;
                if !img_meta.is_svg {
                    *state.stream_target.lock().unwrap_or_else(|e| e.into_inner()) =
                        Some(StreamTarget {
                            token,
                            path: pb.clone(),
                            mime_type: img_meta.mime_type.clone(),
                            file_size: img_meta.file_size,
                        });
                }
                *state.active_doc.lock().unwrap_or_else(|e| e.into_inner()) = ActiveDoc::Streamed;
                OpenPayload::Image(img_meta)
            }
        }
    } else {
        let matched_plugin = {
            let reg = state.plugins.lock().unwrap_or_else(|e| e.into_inner());
            reg.find_for_extension(&extension).cloned()
        };

        let Some(plugin) = matched_plugin else {
            return Err(ViewerError::unsupported(&pb));
        };

        if plugin.info.plugin_type == "converter" {
            let (converted_pdf, temp_dir) = plugins::run_converter_plugin(&plugin, &pb)?;
            let token = state.issue_token(doc_id);
            let pdf_meta = match pdf::open_pdf(&converted_pdf, token.clone()) {
                Ok(m) => m,
                Err(err) => {
                    plugins::cleanup_temp_dir(&temp_dir);
                    return Err(err);
                }
            };
            *state
                .active_temp_dir
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(temp_dir);
            *state.stream_target.lock().unwrap_or_else(|e| e.into_inner()) = Some(StreamTarget {
                token,
                path: converted_pdf,
                mime_type: "application/pdf".into(),
                file_size: pdf_meta.file_size,
            });
            *state.active_doc.lock().unwrap_or_else(|e| e.into_inner()) = ActiveDoc::Streamed;
            OpenPayload::Pdf(pdf_meta)
        } else {
            let (html_entry, _) = plugins::read_renderer_entry(&plugin, &pb)?;
            *state.active_doc.lock().unwrap_or_else(|e| e.into_inner()) =
                ActiveDoc::PluginRenderer(pb.clone());
            OpenPayload::PluginRenderer(PluginRendererMeta {
                plugin_name: plugin.info.name.clone(),
                html_entry,
                file_name: file_name.clone(),
                file_size,
            })
        }
    };

    Ok(OpenFileResponse {
        path,
        file_name,
        file_size,
        extension,
        nav,
        payload,
    })
}

#[tauri::command]
fn get_csv_rows(
    doc_id: u64,
    start_row: u64,
    count: usize,
    state: State<'_, AppState>,
) -> Result<CsvRowsResponse, ViewerError> {
    let idx = {
        let active = state.active_doc.lock().unwrap_or_else(|e| e.into_inner());
        match &*active {
            ActiveDoc::Csv(idx) if idx.doc_id == doc_id => Arc::clone(idx),
            _ => {
                return Ok(CsvRowsResponse {
                    start_row,
                    rows: Vec::new(),
                    total_rows: 0,
                    col_count: 0,
                });
            }
        }
    };
    idx.read_row_range(start_row, count.min(500))
}

#[tauri::command]
fn select_sheet(
    doc_id: u64,
    sheet_index: usize,
    state: State<'_, AppState>,
) -> Result<SpreadsheetOpenResult, ViewerError> {
    let mut active = state.active_doc.lock().unwrap_or_else(|e| e.into_inner());
    match &mut *active {
        ActiveDoc::Spreadsheet(sheet_state) if sheet_state.doc_id == doc_id => {
            sheet_state.select_sheet(sheet_index)
        }
        _ => Err(ViewerError::custom(
            "io_error",
            "No active workbook",
            "The spreadsheet is no longer open.",
        )),
    }
}

#[tauri::command]
fn get_sheet_rows(
    doc_id: u64,
    start_row: usize,
    count: usize,
    state: State<'_, AppState>,
) -> Result<SheetRowsResponse, ViewerError> {
    let active = state.active_doc.lock().unwrap_or_else(|e| e.into_inner());
    match &*active {
        ActiveDoc::Spreadsheet(sheet_state) if sheet_state.doc_id == doc_id => {
            Ok(sheet_state.read_row_range(start_row, count.min(500)))
        }
        _ => Ok(SheetRowsResponse {
            sheet_index: 0,
            start_row,
            rows: Vec::new(),
            total_rows: 0,
            col_count: 0,
        }),
    }
}

#[tauri::command]
fn get_text_lines(
    doc_id: u64,
    start_segment: u64,
    count: usize,
    state: State<'_, AppState>,
) -> Result<TextLinesResponse, ViewerError> {
    let idx = {
        let active = state.active_doc.lock().unwrap_or_else(|e| e.into_inner());
        match &*active {
            ActiveDoc::Text(idx) if idx.doc_id == doc_id => Arc::clone(idx),
            _ => {
                return Ok(TextLinesResponse {
                    start_segment,
                    lines: Vec::new(),
                    total_segments: 0,
                });
            }
        }
    };
    idx.read_segment_range(start_segment, count.min(500))
}

#[tauri::command]
fn get_docx_bytes(state: State<'_, AppState>) -> Result<tauri::ipc::Response, ViewerError> {
    let path = {
        let active = state.active_doc.lock().unwrap_or_else(|e| e.into_inner());
        match &*active {
            ActiveDoc::Docx(p) => p.clone(),
            _ => {
                return Err(ViewerError::custom(
                    "io_error",
                    "No active DOCX",
                    "No DOCX document is currently open.",
                ));
            }
        }
    };
    let bytes = docx::read_docx_bytes(&path)?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
fn open_with_default_app(state: State<'_, AppState>) -> Result<(), ViewerError> {
    let path = state
        .current_attempted_path
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or_else(|| {
            ViewerError::custom(
                "io_error",
                "No file selected",
                "There is no currently selected file to open externally.",
            )
        })?;
    shell_open_default(&path)
}

#[tauri::command]
fn close_document(state: State<'_, AppState>) {
    state.reset_active_doc();
    *state
        .current_attempted_path
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = None;
}

#[tauri::command]
fn list_plugins(state: State<'_, AppState>) -> PluginsOverview {
    let reg = state.plugins.lock().unwrap_or_else(|e| e.into_inner());
    reg.overview()
}

#[tauri::command]
fn reload_plugins(state: State<'_, AppState>) -> PluginsOverview {
    let mut reg = state.plugins.lock().unwrap_or_else(|e| e.into_inner());
    *reg = PluginRegistry::load();
    reg.overview()
}

#[tauri::command]
fn get_plugin_file_bytes(state: State<'_, AppState>) -> Result<tauri::ipc::Response, ViewerError> {
    let path = {
        let active = state.active_doc.lock().unwrap_or_else(|e| e.into_inner());
        match &*active {
            ActiveDoc::PluginRenderer(p) => p.clone(),
            _ => {
                return Err(ViewerError::custom(
                    "io_error",
                    "No active plugin renderer document",
                    "No renderer-plugin document is currently open.",
                ));
            }
        }
    };
    let mut file = fs_readonly::open_readonly(&path)?;
    let size = file
        .metadata()
        .map_err(|e| ViewerError::from_io(&path, &e))?
        .len();
    if size > 50 * 1024 * 1024 {
        return Err(ViewerError::too_large(
            &path,
            50,
            "Files over 50 MB cannot be passed to renderer plugins.",
        ));
    }
    let mut buf = Vec::with_capacity(size as usize);
    std::io::Read::read_to_end(&mut file, &mut buf)
        .map_err(|e| ViewerError::from_io(&path, &e))?;
    Ok(tauri::ipc::Response::new(buf))
}

fn resolve_cli_file_arg(args: &[String], cwd: Option<&Path>) -> Option<String> {
    for arg in args.iter().skip(1) {
        if arg.is_empty() || arg.starts_with('-') {
            continue;
        }
        let pb = PathBuf::from(arg);
        let resolved = if pb.is_absolute() {
            pb
        } else if let Some(base) = cwd {
            base.join(pb)
        } else {
            pb
        };
        return Some(resolved.to_string_lossy().into_owned());
    }
    None
}

fn parse_range_header(raw: &str, total_size: u64) -> Option<(u64, u64)> {
    let trimmed = raw.trim();
    let spec = trimmed.strip_prefix("bytes=")?;
    let first = spec.split(',').next()?.trim();
    let (start_s, end_s) = first.split_once('-')?;

    if start_s.is_empty() {
        // Suffix byte range: bytes=-N
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 || total_size == 0 {
            return None;
        }
        let start = total_size.saturating_sub(suffix);
        Some((start, total_size - 1))
    } else {
        let start: u64 = start_s.parse().ok()?;
        if start >= total_size {
            return None;
        }
        let end = if end_s.is_empty() {
            total_size - 1
        } else {
            end_s.parse::<u64>().ok()?.min(total_size - 1)
        };
        if end < start {
            return None;
        }
        Some((start, end))
    }
}

fn empty_response(status: StatusCode) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(Vec::new())
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    plugins::cleanup_stale_temp_dirs();

    let startup_args: Vec<String> = std::env::args().collect();
    let startup_cwd = std::env::current_dir().ok();
    let initial_file = resolve_cli_file_arg(&startup_args, startup_cwd.as_deref());

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }

            let cwd_path = if cwd.is_empty() {
                None
            } else {
                Some(PathBuf::from(cwd))
            };
            if let Some(file_path) = resolve_cli_file_arg(&argv, cwd_path.as_deref()) {
                let _ = app.emit("open-file", file_path);
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::new(initial_file))
        .register_asynchronous_uri_scheme_protocol("glint", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let method = request.method().clone();
            let uri_path = request.uri().path().to_string();
            let range_header = request
                .headers()
                .get(header::RANGE)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());

            std::thread::spawn(move || {
                // Handle CORS preflight cleanly for WebView2 Range requests
                if method == tauri::http::Method::OPTIONS {
                    let resp = Response::builder()
                        .status(StatusCode::NO_CONTENT)
                        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                        .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, HEAD, OPTIONS")
                        .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "Range")
                        .body(Vec::new())
                        .unwrap_or_else(|_| Response::new(Vec::new()));
                    responder.respond(resp);
                    return;
                }

                let token = uri_path
                    .trim_start_matches('/')
                    .strip_prefix("file/")
                    .unwrap_or("");

                let target = {
                    let state = app.state::<AppState>();
                    let guard = state
                        .stream_target
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    guard.clone()
                };

                let Some(target) = target else {
                    responder.respond(empty_response(StatusCode::FORBIDDEN));
                    return;
                };

                if token != target.token {
                    responder.respond(empty_response(StatusCode::FORBIDDEN));
                    return;
                }

                if method == tauri::http::Method::HEAD {
                    let resp = Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, &target.mime_type)
                        .header(header::CONTENT_LENGTH, target.file_size.to_string())
                        .header(header::ACCEPT_RANGES, "bytes")
                        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                        .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, "Accept-Ranges, Content-Length, Content-Range")
                        .header("X-Content-Type-Options", "nosniff")
                        .body(Vec::new())
                        .unwrap_or_else(|_| Response::new(Vec::new()));
                    responder.respond(resp);
                    return;
                }

                if let Some(ref rh) = range_header {
                    let Some((start, end)) = parse_range_header(rh, target.file_size) else {
                        let resp = Response::builder()
                            .status(StatusCode::RANGE_NOT_SATISFIABLE)
                            .header(header::CONTENT_RANGE, format!("bytes */{}", target.file_size))
                            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                            .body(Vec::new())
                            .unwrap_or_else(|_| Response::new(Vec::new()));
                        responder.respond(resp);
                        return;
                    };

                    match pdf::read_file_range(&target.path, start, end) {
                        Ok((bytes, actual_end, total)) => {
                            let resp = Response::builder()
                                .status(StatusCode::PARTIAL_CONTENT)
                                .header(header::CONTENT_TYPE, &target.mime_type)
                                .header(header::CONTENT_LENGTH, bytes.len().to_string())
                                .header(
                                    header::CONTENT_RANGE,
                                    format!("bytes {}-{}/{}", start, actual_end, total),
                                )
                                .header(header::ACCEPT_RANGES, "bytes")
                                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                                .header(
                                    header::ACCESS_CONTROL_EXPOSE_HEADERS,
                                    "Accept-Ranges, Content-Length, Content-Range",
                                )
                                .header("X-Content-Type-Options", "nosniff")
                                .body(bytes)
                                .unwrap_or_else(|_| Response::new(Vec::new()));
                            responder.respond(resp);
                        }
                        Err(_) => {
                            responder.respond(empty_response(StatusCode::INTERNAL_SERVER_ERROR));
                        }
                    }
                    return;
                }

                // Full read (for images or small PDFs)
                match fs_readonly::open_readonly(&target.path).and_then(|mut f| {
                    use std::io::Read;
                    let mut buf = Vec::with_capacity(target.file_size as usize);
                    f.read_to_end(&mut buf)
                        .map_err(|e| ViewerError::from_io(&target.path, &e))?;
                    Ok(buf)
                }) {
                    Ok(bytes) => {
                        let resp = Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_TYPE, &target.mime_type)
                            .header(header::CONTENT_LENGTH, bytes.len().to_string())
                            .header(header::ACCEPT_RANGES, "bytes")
                            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                            .header(
                                header::ACCESS_CONTROL_EXPOSE_HEADERS,
                                "Accept-Ranges, Content-Length, Content-Range",
                            )
                            .header("X-Content-Type-Options", "nosniff")
                            .body(bytes)
                            .unwrap_or_else(|_| Response::new(Vec::new()));
                        responder.respond(resp);
                    }
                    Err(_) => {
                        responder.respond(empty_response(StatusCode::INTERNAL_SERVER_ERROR));
                    }
                }
            });
        })
        .invoke_handler(tauri::generate_handler![
            get_initial_file,
            open_file,
            get_csv_rows,
            select_sheet,
            get_sheet_rows,
            get_text_lines,
            get_docx_bytes,
            open_with_default_app,
            close_document,
            list_plugins,
            reload_plugins,
            get_plugin_file_bytes,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Glint");

    app.run(|app_handle, event| {
        if let tauri::RunEvent::Exit = event {
            let state = app_handle.state::<AppState>();
            state.reset_active_doc();
        }
    });
}
