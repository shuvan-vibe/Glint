import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  TextIndexProgress,
  TextLine,
  TextLinesResponse,
  TextOpenResult,
  ViewerInstance,
} from '../types';

const LINE_HEIGHT = 20;
const BLOCK_SIZE = 150;
const MAX_CACHED_BLOCKS = 35;
const MAX_SCROLL_HEIGHT = 12_000_000;

export function mountTextViewer(
  container: HTMLElement,
  controls: HTMLElement,
  data: TextOpenResult,
  setStatusRight: (text: string) => void,
  onError: (err: unknown) => void
): ViewerInstance {
  let totalSegments = data.totalSegments;
  let indexingDone = data.indexingDone;
  let wordWrap = false;
  let disposed = false;
  let rafId: number | null = null;

  const blockCache = new Map<number, TextLine[]>();
  const inFlight = new Set<number>();

  // Seed initial lines
  for (let i = 0; i < data.initialLines.length; i += BLOCK_SIZE) {
    blockCache.set(Math.floor(i / BLOCK_SIZE), data.initialLines.slice(i, i + BLOCK_SIZE));
  }

  // Toolbar Word Wrap toggle
  const wrapBtn = document.createElement('button');
  wrapBtn.type = 'button';
  wrapBtn.className = 'tb-btn';
  wrapBtn.setAttribute('aria-pressed', 'false');
  wrapBtn.textContent = 'Word Wrap';
  wrapBtn.title = 'Toggle Word Wrap (Alt+Z)';
  controls.appendChild(wrapBtn);

  const root = document.createElement('div');
  root.className = 'text-root';

  const spacer = document.createElement('div');
  spacer.className = 'text-spacer';

  const layer = document.createElement('div');
  layer.className = 'text-layer';
  spacer.appendChild(layer);
  root.appendChild(spacer);
  container.appendChild(root);

  const updateStatus = (bytesRead?: number) => {
    const segStr = totalSegments.toLocaleString();
    const prog =
      !indexingDone && bytesRead !== undefined && data.fileSize > 0
        ? ` (indexing ${Math.min(99, Math.round((bytesRead / data.fileSize) * 100))}%…)`
        : !indexingDone
          ? ' (indexing…)'
          : '';
    setStatusRight(
      `${data.encoding} • ${segStr} lines${prog} • Wrap: ${wordWrap ? 'On' : 'Off'}`
    );
  };

  const updateSpacer = () => {
    const virtualH = Math.max(LINE_HEIGHT, totalSegments * LINE_HEIGHT);
    spacer.style.height = `${Math.min(virtualH, MAX_SCROLL_HEIGHT)}px`;
  };

  const putCache = (blockIdx: number, lines: TextLine[]) => {
    if (blockCache.has(blockIdx)) blockCache.delete(blockIdx);
    blockCache.set(blockIdx, lines);
    while (blockCache.size > MAX_CACHED_BLOCKS) {
      const oldest = blockCache.keys().next().value;
      if (oldest !== undefined) blockCache.delete(oldest);
    }
  };

  const requestBlock = (blockIdx: number) => {
    if (blockCache.has(blockIdx) || inFlight.has(blockIdx) || disposed) return;
    inFlight.add(blockIdx);
    invoke<TextLinesResponse>('get_text_lines', {
      docId: data.docId,
      startSegment: blockIdx * BLOCK_SIZE,
      count: BLOCK_SIZE,
    })
      .then((res) => {
        inFlight.delete(blockIdx);
        if (disposed) return;
        putCache(blockIdx, res.lines);
        scheduleRender();
      })
      .catch((err) => {
        inFlight.delete(blockIdx);
        if (!disposed) onError(err);
      });
  };

  const render = () => {
    if (disposed) return;
    const viewportH = root.clientHeight || 500;
    const visibleLines = Math.ceil(viewportH / LINE_HEIGHT) + (wordWrap ? 12 : 6);

    if (totalSegments === 0) {
      layer.innerHTML = '';
      return;
    }

    const virtualTotalH = totalSegments * LINE_HEIGHT;
    let firstIdx: number;
    let pixelOffset: number;

    if (virtualTotalH <= MAX_SCROLL_HEIGHT) {
      firstIdx = Math.floor(root.scrollTop / LINE_HEIGHT);
      pixelOffset = wordWrap ? 0 : -(root.scrollTop % LINE_HEIGHT);
    } else {
      const maxScroll = Math.max(1, MAX_SCROLL_HEIGHT - viewportH);
      const ratio = Math.max(0, Math.min(1, root.scrollTop / maxScroll));
      const maxFirst = Math.max(0, totalSegments - Math.floor(viewportH / LINE_HEIGHT));
      firstIdx = Math.floor(ratio * maxFirst);
      pixelOffset = 0;
    }

    const endIdx = Math.min(totalSegments, firstIdx + visibleLines);
    const firstBlock = Math.floor(firstIdx / BLOCK_SIZE);
    const lastBlock = Math.floor(Math.max(0, endIdx - 1) / BLOCK_SIZE);
    for (let b = firstBlock; b <= lastBlock; b++) {
      requestBlock(b);
    }

    const frag = document.createDocumentFragment();
    for (let i = firstIdx; i < endIdx; i++) {
      const block = blockCache.get(Math.floor(i / BLOCK_SIZE));
      const line = block?.[i % BLOCK_SIZE];

      const row = document.createElement('div');
      row.className = 'text-line';

      const gutter = document.createElement('span');
      gutter.className = 'text-gutter';
      gutter.textContent = line
        ? line.lineNumber !== null
          ? String(line.lineNumber)
          : '↳'
        : '';

      const content = document.createElement('span');
      content.className = 'text-content';
      content.textContent = line ? (line.text.length > 0 ? line.text : ' ') : '…';

      row.appendChild(gutter);
      row.appendChild(content);
      frag.appendChild(row);
    }

    layer.innerHTML = '';
    layer.style.transform = pixelOffset ? `translateY(${pixelOffset}px)` : '';
    layer.appendChild(frag);
  };

  const scheduleRender = () => {
    if (rafId !== null || disposed) return;
    rafId = requestAnimationFrame(() => {
      rafId = null;
      render();
    });
  };

  const toggleWrap = () => {
    wordWrap = !wordWrap;
    wrapBtn.classList.toggle('active', wordWrap);
    wrapBtn.setAttribute('aria-pressed', String(wordWrap));
    root.classList.toggle('wrap', wordWrap);
    updateStatus();
    scheduleRender();
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.altKey && e.key.toLowerCase() === 'z') {
      e.preventDefault();
      toggleWrap();
    }
  };

  wrapBtn.addEventListener('click', toggleWrap);
  root.addEventListener('scroll', scheduleRender, { passive: true });
  window.addEventListener('resize', scheduleRender, { passive: true });
  window.addEventListener('keydown', onKeyDown);

  updateSpacer();
  updateStatus();
  scheduleRender();

  let unlisten: UnlistenFn | null = null;
  if (!indexingDone) {
    listen<TextIndexProgress>('text-index-progress', (event) => {
      if (disposed || event.payload.docId !== data.docId) return;
      totalSegments = event.payload.totalSegments;
      indexingDone = event.payload.done;
      updateSpacer();
      updateStatus(event.payload.bytesRead);
      scheduleRender();
    }).then((fn) => {
      if (disposed) {
        fn();
      } else {
        unlisten = fn;
      }
    });
  }

  return {
    dispose() {
      disposed = true;
      if (rafId !== null) cancelAnimationFrame(rafId);
      if (unlisten) unlisten();
      root.removeEventListener('scroll', scheduleRender);
      window.removeEventListener('resize', scheduleRender);
      window.removeEventListener('keydown', onKeyDown);
      blockCache.clear();
      inFlight.clear();
    },
  };
}
