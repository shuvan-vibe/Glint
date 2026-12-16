# Glint

Lightweight, fast, strictly **read-only** universal file viewer for Windows 10/11 built with **Tauri 2** (Rust + WebView2) and **vanilla TypeScript + Vite**.

Glint never edits, saves, or writes to opened files. Every file is opened with OS read-only access (`GENERIC_READ` with shared read/write/delete access on Windows), all document content is treated as untrusted, and zero network calls or telemetry exist.

---

## Supported Formats

### Built-in Core Formats (Phase 1)

| Category | Extensions | Viewing Features |
| :--- | :--- | :--- |
| **PDF** | `.pdf` | Local `pdf.js` rendering, virtualized continuous page scroll, HiDPI zoom (`Fit Width`, `Fit Page`, `Ctrl+Wheel`), selectable text layer, `Ctrl+F` search with match highlighting. |
| **CSV / TSV** | `.csv`, `.tsv`, `.tab` | Streamed in Rust with strided byte-offset index so 500 MB+ files open immediately. Virtual-scrolled table, sticky header row, auto-detected delimiter (`,`, `\t`, `;`, `\|`) & encoding (`UTF-8`, `UTF-8 BOM`, fallback `Windows-1252`). |
| **Spreadsheets** | `.xlsx`, `.xls`, `.xlsm`, `.ods` | Parsed in Rust with `calamine`, worksheet tabs, shared virtual-scrolled table, cell values only (no formula editing). |
| **Word Documents** | `.docx` | Converted locally with `mammoth`, sanitized with `DOMPurify`, rendered inside an isolated `<iframe sandbox="">` with a strict offline CSP and layout notice. |
| **Text, Logs & Code** | `.txt`, `.log`, `.md`, `.json`, `.xml`, `.ini`, `.toml`, `.yaml`, `.yml`, `.rs`, `.ts`, `.js`, `.py`, `.c`, `.cpp`, `.cs`, `.java`, `.go`, `.sql`, `.ps1`, `.bat`, `.html`, `.css`, `README`, `LICENSE`, `Makefile`, `Dockerfile`, etc. | Monospace view, streamed virtual scrolling for huge log files, line numbers, word wrap toggle (`Alt+Z`), auto encoding detection. |
| **Images** | `.png`, `.jpg`, `.jpeg`, `.gif`, `.webp`, `.bmp`, `.svg`, `.ico` | Fit-to-window, 1:1 actual size, cursor-centered wheel zoom, click-drag pan, automatic `DOMPurify` + `<img>` sandboxing for `.svg`. |

### Plugin Formats (Phase 2 — `libreoffice-convert`)

| Plugin | Extensions | Requirements |
| :--- | :--- | :--- |
| **`libreoffice-convert`** | `.doc`, `.ppt`, `.pptx`, `.odt`, `.odp`, `.rtf` | Uses local LibreOffice (`soffice --headless --convert-to pdf`) into an isolated temp folder and opens the result in Glint's built-in PDF viewer. Temp files are deleted immediately on close or exit. Auto-detects LibreOffice installation and shows a clear message if missing. |

---

## Plugin System

Plugins live in a `plugins/` folder next to `Glint.exe`. Each plugin is a subfolder containing a `plugin.json` manifest:

```json
{
  "name": "libreoffice-convert",
  "version": "1.0.0",
  "extensions": ["doc", "ppt", "pptx", "odt", "odp", "rtf"],
  "type": "converter",
  "entry": "libreoffice-convert.exe"
}
```

- **`converter`** plugins run an external command (`<entry> <input_path> <temp_output_dir>`) that produces a `.pdf` in a temporary folder; Glint opens the PDF in its built-in PDF viewer and deletes the temp folder on file switch, close, or app exit.
- **`renderer`** plugins supply a local HTML/JS entry rendered inside a sandboxed `<iframe sandbox="allow-scripts">` (without `allow-same-origin`) that receives read-only file bytes via `postMessage`.
- Broken or invalid plugins fail safely and appear with their error status in **Settings → Plugins** (`Ctrl+,`) without affecting the app.

---

## App Behavior & Shortcuts

- **Open files via:** `File → Open…`, `Ctrl+O`, drag-and-drop onto the window, or command-line argument (`glint.exe "C:\path\to\file.pdf"`).
- **Single instance:** Opening another file while Glint is running opens it in the existing window.
- **Folder navigation:** `Left` / `Right` arrow keys move to the previous / next supported file in the same folder.
- **Theme:** Automatically matches Windows 10/11 Light and Dark mode live.
- **Unsupported & error handling:** Unsupported files show file name, type, size, and an **Open with default app** button; locked, missing, corrupt, or oversized files show a clean error screen without crashing.

---

## Prerequisites (Windows 10/11)

- [Rust](https://rustup.rs/) (stable MSVC toolchain)
- [Node.js](https://nodejs.org/) (v20+)
- Microsoft Edge WebView2 Runtime (preinstalled on Windows 11; the NSIS installer includes the WebView2 bootstrapper for Windows 10)

---

## Build & Run Commands

> **PowerShell Note:** On systems where PowerShell blocks `.ps1` scripts, use `npm.cmd` and `npx.cmd` as shown below.

### 1. Install dependencies
```powershell
npm.cmd install
```

### 2. Run in development mode
```powershell
# Build the zero-dependency libreoffice-convert plugin binary once
rustc -O -C strip=symbols src-tauri/src/bin/libreoffice_convert.rs -o plugins/libreoffice-convert/libreoffice-convert.exe

npm.cmd run tauri dev
```

### 3. Run Rust tests & frontend typecheck
```powershell
cargo test --manifest-path src-tauri/Cargo.toml
npm.cmd run build
```

### 4. Build release (NSIS Installer + Portable EXE)
```powershell
npm.cmd run build:release
```

Outputs are placed in `release/`:
- `release/Glint_0.1.0_x64-setup.exe` — NSIS installer with optional per-type *"Open with"* file association checkboxes (`.pdf`, `.csv`, `.xlsx`, `.docx`, `.txt`) and embedded WebView2 bootstrapper. Never forces itself as default.
- `release/Glint_0.1.0_x64-portable/Glint.exe` — Portable executable (includes `WebView2Loader.dll` alongside `Glint.exe` when compiled with the `x86_64-pc-windows-gnu` toolchain; compiling with `x86_64-pc-windows-msvc` links it statically into a single `.exe`).

---

## Project Structure

```text
src/                          # Vanilla TypeScript + Vite frontend (zero UI/CSS frameworks)
├── main.ts                   # App shell, shortcuts, drag-drop, single-instance, error/unsupported screens
├── styles.css                # Auto dark/light CSS variables and viewer styles
├── types.ts                  # Shared IPC types
├── components/
│   └── virtual-table.ts      # Scaled virtual-scrolled table (CSV + Spreadsheets)
└── viewers/
    ├── pdf-viewer.ts
    ├── csv-viewer.ts
    ├── spreadsheet-viewer.ts
    ├── docx-viewer.ts
    ├── text-viewer.ts
    └── image-viewer.ts

src-tauri/src/                # Rust backend (one module per format)
├── main.rs / lib.rs          # Tauri 2 setup, single-instance, glint:// range protocol, IPC commands
├── fs_readonly.rs            # Centralized read-only file opener, folder navigation, Win32 ShellExecuteW
├── encoding.rs               # UTF-8 / UTF-8 BOM / Windows-1252 decoder & binary guard
├── error.rs                  # Structured ViewerError
├── pdf.rs
├── csv_format.rs
├── spreadsheet.rs
├── docx.rs
├── text.rs
└── image.rs
```
