import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import {
  formatBytes,
  type FolderNavInfo,
  type OpenFileResponse,
  type ViewerError,
  type ViewerInstance,
} from './types';
import { mountCsvViewer } from './viewers/csv-viewer';
import { mountDocxViewer } from './viewers/docx-viewer';
import { mountImageViewer } from './viewers/image-viewer';
import { mountPdfViewer } from './viewers/pdf-viewer';
import { mountPluginRendererViewer } from './viewers/plugin-renderer-viewer';
import { mountSpreadsheetViewer } from './viewers/spreadsheet-viewer';
import { mountTextViewer } from './viewers/text-viewer';
import {
  isSettingsModalOpen,
  openSettingsModal,
  type PluginsOverview,
} from './components/settings-modal';

const fileMenuBtn = document.getElementById('file-menu-btn') as HTMLButtonElement;
const fileMenu = document.getElementById('file-menu') as HTMLElement;
const menuOpen = document.getElementById('menu-open') as HTMLButtonElement;
const menuClose = document.getElementById('menu-close') as HTMLButtonElement;
const menuSettings = document.getElementById('menu-settings') as HTMLButtonElement;
const settingsBtn = document.getElementById('settings-btn') as HTMLButtonElement;
const quickOpenBtn = document.getElementById('quick-open-btn') as HTMLButtonElement;
const fileTitleGroup = document.getElementById('file-title-group') as HTMLElement;
const formatBadge = document.getElementById('format-badge') as HTMLElement;
const fileNameEl = document.getElementById('file-name') as HTMLElement;
const viewerControls = document.getElementById('viewer-controls') as HTMLElement;
const folderNavEl = document.getElementById('folder-nav') as HTMLElement;
const navPrevBtn = document.getElementById('nav-prev') as HTMLButtonElement;
const navNextBtn = document.getElementById('nav-next') as HTMLButtonElement;
const navCounter = document.getElementById('nav-counter') as HTMLElement;
const viewport = document.getElementById('viewport') as HTMLElement;
const dropOverlay = document.getElementById('drop-overlay') as HTMLElement;
const statusLeft = document.getElementById('status-left') as HTMLElement;
const statusRight = document.getElementById('status-right') as HTMLElement;

let activeViewer: ViewerInstance | null = null;
let currentNav: FolderNavInfo | null = null;
let openSeq = 0;

function closeMenu() {
  fileMenu.hidden = true;
  fileMenuBtn.setAttribute('aria-expanded', 'false');
}

function setStatusRight(text: string) {
  statusRight.textContent = text;
}

function disposeActiveViewer() {
  if (activeViewer) {
    activeViewer.dispose();
    activeViewer = null;
  }
  viewerControls.innerHTML = '';
  viewport.innerHTML = '';
}

function updateFolderNav(nav: FolderNavInfo | null) {
  currentNav = nav;
  if (!nav || nav.total <= 1 || nav.currentIndex === 0) {
    folderNavEl.hidden = true;
    return;
  }
  folderNavEl.hidden = false;
  navCounter.textContent = `${nav.currentIndex} / ${nav.total}`;
  navPrevBtn.disabled = !nav.prevPath;
  navNextBtn.disabled = !nav.nextPath;
}

function renderWelcome() {
  disposeActiveViewer();
  fileTitleGroup.hidden = true;
  menuClose.disabled = true;
  updateFolderNav(null);
  statusLeft.textContent = 'Read-only viewer • No file open';
  statusRight.textContent = '';
  void getCurrentWindow().setTitle('Glint');

  const screen = document.createElement('div');
  screen.className = 'state-screen';

  const card = document.createElement('div');
  card.className = 'state-card';
  card.innerHTML = `
    <h1>Glint</h1>
    <p>Fast, strictly read-only universal file viewer.<br/>Drop any file here or press <strong>Ctrl+O</strong> to open.</p>
    <div class="format-chips">
      <span class="chip">PDF</span>
      <span class="chip">CSV / TSV</span>
      <span class="chip">XLSX / XLS / ODS</span>
      <span class="chip">DOCX</span>
      <span class="chip">Text &amp; Code</span>
      <span class="chip">Images &amp; SVG</span>
    </div>
  `;

  const actions = document.createElement('div');
  actions.className = 'state-actions';

  const btn = document.createElement('button');
  btn.type = 'button';
  btn.className = 'primary-btn';
  btn.textContent = 'Open File…';
  btn.addEventListener('click', () => void promptOpenFile());
  actions.appendChild(btn);

  card.appendChild(actions);
  screen.appendChild(card);
  viewport.appendChild(screen);
}

function normalizeError(err: unknown, fallbackPath?: string): ViewerError {
  if (err && typeof err === 'object' && 'kind' in err && 'title' in err) {
    return err as ViewerError;
  }
  const msg = err instanceof Error ? err.message : String(err);
  const name = fallbackPath ? fallbackPath.split(/[\\/]/).pop() ?? fallbackPath : null;
  return {
    kind: 'io_error',
    title: 'Unable to open file',
    message: msg || 'An unexpected error occurred while reading the file.',
    fileName: name,
    fileSize: null,
    fileType: null,
    canOpenDefault: Boolean(fallbackPath),
  };
}

function renderErrorOrUnsupported(err: ViewerError) {
  disposeActiveViewer();
  menuClose.disabled = false;
  updateFolderNav(null);

  if (err.fileName) {
    fileTitleGroup.hidden = false;
    formatBadge.textContent = err.kind === 'unsupported' ? 'FILE' : 'ERROR';
    fileNameEl.textContent = err.fileName;
    void getCurrentWindow().setTitle(`${err.fileName} — Glint`);
  }

  statusLeft.textContent = err.kind === 'unsupported' ? 'Unsupported format' : err.title;
  statusRight.textContent = err.fileSize !== null ? formatBytes(err.fileSize) : '';

  const screen = document.createElement('div');
  screen.className = 'state-screen';

  const card = document.createElement('div');
  card.className = 'state-card';

  const h2 = document.createElement('h2');
  h2.textContent = err.title;
  card.appendChild(h2);

  const p = document.createElement('p');
  p.textContent = err.message;
  card.appendChild(p);

  if (err.fileName || err.fileSize !== null || err.fileType) {
    const dl = document.createElement('dl');
    dl.className = 'state-meta';
    const rows: [string, string][] = [];
    if (err.fileName) rows.push(['File', err.fileName]);
    if (err.fileType) rows.push(['Type', err.fileType]);
    if (err.fileSize !== null) {
      rows.push(['Size', `${formatBytes(err.fileSize)} (${err.fileSize.toLocaleString()} bytes)`]);
    }
    for (const [k, v] of rows) {
      const dt = document.createElement('dt');
      dt.textContent = k;
      const dd = document.createElement('dd');
      dd.textContent = v;
      dl.append(dt, dd);
    }
    card.appendChild(dl);
  }

  const actions = document.createElement('div');
  actions.className = 'state-actions';

  if (err.canOpenDefault) {
    const defaultBtn = document.createElement('button');
    defaultBtn.type = 'button';
    defaultBtn.className = 'primary-btn';
    defaultBtn.textContent = 'Open with default app';
    defaultBtn.addEventListener('click', async () => {
      try {
        await invoke('open_with_default_app');
      } catch (openErr) {
        statusRight.textContent =
          openErr && typeof openErr === 'object' && 'message' in openErr
            ? String((openErr as { message: string }).message)
            : 'Could not launch default app';
      }
    });
    actions.appendChild(defaultBtn);
  }

  const anotherBtn = document.createElement('button');
  anotherBtn.type = 'button';
  anotherBtn.className = 'secondary-btn';
  anotherBtn.textContent = 'Open Another File…';
  anotherBtn.addEventListener('click', () => void promptOpenFile());
  actions.appendChild(anotherBtn);

  card.appendChild(actions);
  screen.appendChild(card);
  viewport.appendChild(screen);
}

async function openFile(path: string) {
  const seq = ++openSeq;
  closeMenu();
  statusLeft.textContent = `Opening ${path}…`;
  statusRight.textContent = '';

  try {
    const res = await invoke<OpenFileResponse>('open_file', { path });
    if (seq !== openSeq) return;

    disposeActiveViewer();
    fileTitleGroup.hidden = false;
    menuClose.disabled = false;
    formatBadge.textContent = (res.extension || res.payload.kind).toUpperCase();
    fileNameEl.textContent = res.fileName;
    fileNameEl.title = res.path;
    updateFolderNav(res.nav);
    statusLeft.textContent = `Read-only • ${formatBytes(res.fileSize)} • ${res.path}`;
    void getCurrentWindow().setTitle(`${res.fileName} — Glint`);

    const onViewerError = (err: unknown) => {
      if (seq !== openSeq) return;
      renderErrorOrUnsupported(normalizeError(err, res.path));
    };

    switch (res.payload.kind) {
      case 'pdf':
        activeViewer = mountPdfViewer(
          viewport,
          viewerControls,
          res.payload,
          setStatusRight,
          onViewerError
        );
        break;
      case 'csv':
        activeViewer = mountCsvViewer(
          viewport,
          viewerControls,
          res.payload,
          setStatusRight,
          onViewerError
        );
        break;
      case 'spreadsheet':
        activeViewer = mountSpreadsheetViewer(
          viewport,
          viewerControls,
          res.payload,
          setStatusRight,
          onViewerError
        );
        break;
      case 'docx':
        activeViewer = mountDocxViewer(
          viewport,
          viewerControls,
          res.payload,
          setStatusRight,
          onViewerError
        );
        break;
      case 'text':
        activeViewer = mountTextViewer(
          viewport,
          viewerControls,
          res.payload,
          setStatusRight,
          onViewerError
        );
        break;
      case 'image':
        activeViewer = mountImageViewer(
          viewport,
          viewerControls,
          res.payload,
          setStatusRight,
          onViewerError
        );
        break;
      case 'pluginrenderer':
        activeViewer = mountPluginRendererViewer(
          viewport,
          viewerControls,
          res.payload,
          setStatusRight,
          onViewerError
        );
        break;
    }

    viewport.focus({ preventScroll: true });
  } catch (err) {
    if (seq !== openSeq) return;
    renderErrorOrUnsupported(normalizeError(err, path));
  }
}

async function promptOpenFile() {
  closeMenu();
  const baseExts = [
    'pdf',
    'csv',
    'tsv',
    'xlsx',
    'xls',
    'xlsm',
    'ods',
    'docx',
    'txt',
    'log',
    'md',
    'json',
    'xml',
    'ini',
    'yaml',
    'yml',
    'toml',
    'png',
    'jpg',
    'jpeg',
    'gif',
    'webp',
    'bmp',
    'svg',
    'ico',
  ];

  try {
    const overview = await invoke<PluginsOverview>('list_plugins');
    for (const p of overview.plugins) {
      if (p.status === 'active') {
        for (const ext of p.extensions) {
          if (!baseExts.includes(ext)) baseExts.push(ext);
        }
      }
    }
  } catch {
    // Ignore if plugin list fails
  }

  const selected = await openDialog({
    multiple: false,
    directory: false,
    filters: [
      { name: 'All Supported Files', extensions: baseExts },
      { name: 'All Files', extensions: ['*'] },
    ],
  });

  if (typeof selected === 'string' && selected.length > 0) {
    await openFile(selected);
  }
}

// Menu & Toolbar bindings
fileMenuBtn.addEventListener('click', (e) => {
  e.stopPropagation();
  const next = !fileMenu.hidden;
  fileMenu.hidden = next;
  fileMenuBtn.setAttribute('aria-expanded', String(!next));
});

document.addEventListener('click', () => closeMenu());
menuOpen.addEventListener('click', () => void promptOpenFile());
quickOpenBtn.addEventListener('click', () => void promptOpenFile());
menuClose.addEventListener('click', async () => {
  closeMenu();
  await invoke('close_document');
  renderWelcome();
});
menuSettings.addEventListener('click', () => {
  closeMenu();
  openSettingsModal();
});
settingsBtn.addEventListener('click', () => {
  closeMenu();
  openSettingsModal();
});

navPrevBtn.addEventListener('click', () => {
  if (currentNav?.prevPath) void openFile(currentNav.prevPath);
});

navNextBtn.addEventListener('click', () => {
  if (currentNav?.nextPath) void openFile(currentNav.nextPath);
});

// Global shortcuts: Ctrl+O, Ctrl+, (Settings), and Left/Right folder navigation
window.addEventListener('keydown', (e) => {
  if (e.ctrlKey && e.key.toLowerCase() === 'o') {
    e.preventDefault();
    void promptOpenFile();
    return;
  }

  if (e.ctrlKey && e.key === ',') {
    e.preventDefault();
    openSettingsModal();
    return;
  }

  if (isSettingsModalOpen()) return;

  const target = e.target as HTMLElement | null;
  const inInput =
    target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable);
  if (inInput || e.ctrlKey || e.altKey || e.metaKey || e.shiftKey) return;

  if (e.key === 'ArrowLeft' && currentNav?.prevPath) {
    e.preventDefault();
    void openFile(currentNav.prevPath);
  } else if (e.key === 'ArrowRight' && currentNav?.nextPath) {
    e.preventDefault();
    void openFile(currentNav.nextPath);
  }
});

// Live Windows Dark/Light Theme propagation
const darkMedia = window.matchMedia('(prefers-color-scheme: dark)');
darkMedia.addEventListener('change', (e) => {
  activeViewer?.onThemeChange?.(e.matches);
});

// Native Tauri 2 OS Drag & Drop
void getCurrentWindow().onDragDropEvent((event) => {
  if (event.payload.type === 'enter' || event.payload.type === 'over') {
    dropOverlay.hidden = false;
  } else if (event.payload.type === 'leave') {
    dropOverlay.hidden = true;
  } else if (event.payload.type === 'drop') {
    dropOverlay.hidden = true;
    const first = event.payload.paths?.[0];
    if (first) {
      void openFile(first);
    }
  }
});

// Single-instance forwarded file opens
void listen<string>('open-file', (event) => {
  if (event.payload) {
    void openFile(event.payload);
  }
});

// Startup: check CLI argument or show Welcome screen
renderWelcome();
void invoke<string | null>('get_initial_file').then((initialPath) => {
  if (initialPath) {
    void openFile(initialPath);
  }
});
