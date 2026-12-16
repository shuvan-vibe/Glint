import { convertFileSrc } from '@tauri-apps/api/core';
import type { PDFDocumentProxy, PDFPageProxy } from 'pdfjs-dist';
import type { PdfMeta, ViewerInstance } from '../types';

interface PageSlot {
  pageNum: number;
  wrap: HTMLElement;
  canvas: HTMLCanvasElement | null;
  textDiv: HTMLElement | null;
  renderedScale: number;
  baseWidth: number;
  baseHeight: number;
  rendering: boolean;
}

interface SearchMatch {
  pageNum: number;
  spanIndex: number;
}

let workerInitialized = false;

export function mountPdfViewer(
  container: HTMLElement,
  controls: HTMLElement,
  meta: PdfMeta,
  setStatusRight: (text: string) => void,
  onError: (err: unknown) => void
): ViewerInstance {
  let disposed = false;
  let pdfDoc: PDFDocumentProxy | null = null;
  let pdfjsLib: typeof import('pdfjs-dist') | null = null;
  let scale = 1.0;
  let fitMode: 'width' | 'page' | 'manual' = 'width';
  let slots: PageSlot[] = [];
  let pageTextCache = new Map<number, string[]>();
  let searchQuery = '';
  let searchMatches: SearchMatch[] = [];
  let activeMatchIdx = -1;
  let searchToken = 0;
  let scrollRaf: number | null = null;

  // Toolbar Controls
  const pageIndicator = document.createElement('span');
  pageIndicator.className = 'tb-label';
  pageIndicator.textContent = 'Loading…';

  const sep1 = document.createElement('span');
  sep1.className = 'tb-sep';

  const zoomOutBtn = document.createElement('button');
  zoomOutBtn.type = 'button';
  zoomOutBtn.className = 'tb-btn icon-btn';
  zoomOutBtn.innerHTML = '<svg class="ic" viewBox="0 0 16 16" aria-hidden="true"><path d="M3.5 8h9"/></svg>';
  zoomOutBtn.title = 'Zoom Out (Ctrl+-)';
  zoomOutBtn.setAttribute('aria-label', 'Zoom out');

  const zoomLabel = document.createElement('span');
  zoomLabel.className = 'tb-label';
  zoomLabel.textContent = '100%';

  const zoomInBtn = document.createElement('button');
  zoomInBtn.type = 'button';
  zoomInBtn.className = 'tb-btn icon-btn';
  zoomInBtn.innerHTML = '<svg class="ic" viewBox="0 0 16 16" aria-hidden="true"><path d="M8 3.5v9M3.5 8h9"/></svg>';
  zoomInBtn.title = 'Zoom In (Ctrl++)';
  zoomInBtn.setAttribute('aria-label', 'Zoom in');

  const fitSeg = document.createElement('div');
  fitSeg.className = 'segmented';
  fitSeg.setAttribute('role', 'group');
  fitSeg.setAttribute('aria-label', 'PDF Zoom Mode');

  const fitWidthBtn = document.createElement('button');
  fitWidthBtn.type = 'button';
  fitWidthBtn.setAttribute('aria-pressed', 'true');
  fitWidthBtn.textContent = 'Fit Width';

  const fitPageBtn = document.createElement('button');
  fitPageBtn.type = 'button';
  fitPageBtn.setAttribute('aria-pressed', 'false');
  fitPageBtn.textContent = 'Fit Page';

  fitSeg.append(fitWidthBtn, fitPageBtn);

  const sep2 = document.createElement('span');
  sep2.className = 'tb-sep';

  const findBtn = document.createElement('button');
  findBtn.type = 'button';
  findBtn.className = 'tb-btn';
  findBtn.innerHTML = '<svg class="ic ic-sm" viewBox="0 0 16 16" aria-hidden="true"><circle cx="7" cy="7" r="4.25"/><path d="m10.5 10.5 3 3"/></svg><span>Find</span>';
  findBtn.title = 'Find in Document (Ctrl+F)';

  controls.append(
    pageIndicator,
    sep1,
    zoomOutBtn,
    zoomLabel,
    zoomInBtn,
    fitSeg,
    sep2,
    findBtn
  );

  // Floating Search Pill (Functional Layer Glass)
  const searchBar = document.createElement('div');
  searchBar.className = 'pdf-search-bar glass-surface';
  searchBar.hidden = true;

  const searchInput = document.createElement('input');
  searchInput.type = 'text';
  searchInput.placeholder = 'Find in PDF…';
  searchInput.setAttribute('aria-label', 'Find in PDF');

  const searchCount = document.createElement('span');
  searchCount.className = 'pdf-search-count';
  searchCount.setAttribute('aria-live', 'polite');
  searchCount.textContent = '';

  const prevMatchBtn = document.createElement('button');
  prevMatchBtn.type = 'button';
  prevMatchBtn.className = 'tb-btn icon-btn';
  prevMatchBtn.innerHTML = '<svg class="ic" viewBox="0 0 16 16" aria-hidden="true"><path d="M4 10l4-4 4 4"/></svg>';
  prevMatchBtn.title = 'Previous Match (Shift+Enter)';
  prevMatchBtn.setAttribute('aria-label', 'Previous match');

  const nextMatchBtn = document.createElement('button');
  nextMatchBtn.type = 'button';
  nextMatchBtn.className = 'tb-btn icon-btn';
  nextMatchBtn.innerHTML = '<svg class="ic" viewBox="0 0 16 16" aria-hidden="true"><path d="M4 6l4 4 4-4"/></svg>';
  nextMatchBtn.title = 'Next Match (Enter)';
  nextMatchBtn.setAttribute('aria-label', 'Next match');

  const closeSearchBtn = document.createElement('button');
  closeSearchBtn.type = 'button';
  closeSearchBtn.className = 'tb-btn icon-btn';
  closeSearchBtn.innerHTML = '<svg class="ic" viewBox="0 0 16 16" aria-hidden="true"><path d="m4.5 4.5 7 7m0-7-7 7"/></svg>';
  closeSearchBtn.title = 'Close Search (Esc)';
  closeSearchBtn.setAttribute('aria-label', 'Close search');

  searchBar.append(searchInput, searchCount, prevMatchBtn, nextMatchBtn, closeSearchBtn);

  // Scroll container
  const root = document.createElement('div');
  root.className = 'pdf-root';

  const pagesEl = document.createElement('div');
  pagesEl.className = 'pdf-pages';
  root.appendChild(pagesEl);

  container.appendChild(searchBar);
  container.appendChild(root);

  const updateZoomUI = () => {
    zoomLabel.textContent = `${Math.round(scale * 100)}%`;
    fitWidthBtn.setAttribute('aria-pressed', String(fitMode === 'width'));
    fitPageBtn.setAttribute('aria-pressed', String(fitMode === 'page'));
  };

  const computeFitScale = (mode: 'width' | 'page'): number => {
    if (slots.length === 0) return 1.0;
    const ref = slots[0];
    const vw = Math.max(200, root.clientWidth - 48);
    const vh = Math.max(200, root.clientHeight - 40);
    if (mode === 'width') {
      return Math.max(0.25, Math.min(4.0, vw / ref.baseWidth));
    }
    return Math.max(0.25, Math.min(4.0, Math.min(vw / ref.baseWidth, vh / ref.baseHeight)));
  };

  const applySlotSizes = () => {
    for (const slot of slots) {
      slot.wrap.style.width = `${Math.round(slot.baseWidth * scale)}px`;
      slot.wrap.style.height = `${Math.round(slot.baseHeight * scale)}px`;
    }
  };

  const applyHighlightsToSlot = (slot: PageSlot) => {
    if (!slot.textDiv) return;
    const spans = slot.textDiv.querySelectorAll('span');
    spans.forEach((sp) => {
      sp.classList.remove('pdf-match', 'pdf-match-active');
    });

    if (!searchQuery || searchMatches.length === 0) return;

    const active = activeMatchIdx >= 0 ? searchMatches[activeMatchIdx] : null;
    for (const m of searchMatches) {
      if (m.pageNum === slot.pageNum && m.spanIndex < spans.length) {
        const isCurrent =
          active !== null && active.pageNum === m.pageNum && active.spanIndex === m.spanIndex;
        spans[m.spanIndex].classList.add(isCurrent ? 'pdf-match-active' : 'pdf-match');
      }
    }
  };

  const unloadSlot = (slot: PageSlot) => {
    if (slot.canvas) {
      slot.canvas.width = 0;
      slot.canvas.height = 0;
      slot.canvas.remove();
      slot.canvas = null;
    }
    if (slot.textDiv) {
      slot.textDiv.remove();
      slot.textDiv = null;
    }
    slot.renderedScale = 0;
  };

  const renderSlot = async (slot: PageSlot) => {
    if (disposed || !pdfDoc || !pdfjsLib || slot.rendering) return;
    if (slot.renderedScale === scale && slot.canvas) {
      applyHighlightsToSlot(slot);
      return;
    }

    slot.rendering = true;
    const targetScale = scale;

    try {
      const page: PDFPageProxy = await pdfDoc.getPage(slot.pageNum);
      if (disposed || targetScale !== scale) {
        slot.rendering = false;
        return;
      }

      const baseVp = page.getViewport({ scale: 1 });
      if (
        Math.abs(baseVp.width - slot.baseWidth) > 1 ||
        Math.abs(baseVp.height - slot.baseHeight) > 1
      ) {
        slot.baseWidth = baseVp.width;
        slot.baseHeight = baseVp.height;
        slot.wrap.style.width = `${Math.round(baseVp.width * targetScale)}px`;
        slot.wrap.style.height = `${Math.round(baseVp.height * targetScale)}px`;
      }

      const viewport = page.getViewport({ scale: targetScale });
      const dpr = Math.min(window.devicePixelRatio || 1, 2.5);

      const canvas = document.createElement('canvas');
      canvas.width = Math.floor(viewport.width * dpr);
      canvas.height = Math.floor(viewport.height * dpr);
      canvas.style.width = `${viewport.width}px`;
      canvas.style.height = `${viewport.height}px`;

      const ctx = canvas.getContext('2d', { alpha: false });
      if (!ctx) {
        slot.rendering = false;
        return;
      }

      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      await page.render({ canvasContext: ctx, viewport }).promise;
      if (disposed || targetScale !== scale) {
        canvas.width = 0;
        canvas.height = 0;
        slot.rendering = false;
        return;
      }

      // Render selectable text layer
      const textDiv = document.createElement('div');
      textDiv.className = 'textLayer';
      textDiv.style.setProperty('--scale-factor', String(targetScale));
      textDiv.style.width = `${viewport.width}px`;
      textDiv.style.height = `${viewport.height}px`;

      const textContent = await page.getTextContent();
      if (disposed || targetScale !== scale) {
        canvas.width = 0;
        canvas.height = 0;
        slot.rendering = false;
        return;
      }

      const textLayer = new pdfjsLib.TextLayer({
        textContentSource: textContent,
        container: textDiv,
        viewport,
      });
      await textLayer.render();

      if (disposed || targetScale !== scale) {
        canvas.width = 0;
        canvas.height = 0;
        slot.rendering = false;
        return;
      }

      // Swap into DOM cleanly
      unloadSlot(slot);
      slot.canvas = canvas;
      slot.textDiv = textDiv;
      slot.renderedScale = targetScale;
      slot.wrap.appendChild(canvas);
      slot.wrap.appendChild(textDiv);
      applyHighlightsToSlot(slot);
    } catch {
      // Ignore canceled renders on fast zoom/scroll
    } finally {
      slot.rendering = false;
    }
  };

  const updateVisiblePages = () => {
    if (disposed || slots.length === 0) return;

    const top = root.scrollTop;
    const bottom = top + root.clientHeight;
    const buffer = root.clientHeight * 1.1;

    let currentVisiblePage = 1;
    let bestOverlap = -1;

    for (const slot of slots) {
      const sTop = slot.wrap.offsetTop;
      const sBottom = sTop + slot.wrap.offsetHeight;

      const overlap = Math.max(0, Math.min(bottom, sBottom) - Math.max(top, sTop));
      if (overlap > bestOverlap) {
        bestOverlap = overlap;
        currentVisiblePage = slot.pageNum;
      }

      if (sBottom >= top - buffer && sTop <= bottom + buffer) {
        void renderSlot(slot);
      } else if (slot.canvas) {
        unloadSlot(slot);
      }
    }

    pageIndicator.textContent = `Page ${currentVisiblePage} / ${slots.length}`;
    setStatusRight(`PDF • ${slots.length} pages • ${Math.round(scale * 100)}%`);
  };

  const scheduleVisibleUpdate = () => {
    if (scrollRaf !== null || disposed) return;
    scrollRaf = requestAnimationFrame(() => {
      scrollRaf = null;
      updateVisiblePages();
    });
  };

  const setScale = (nextScale: number, mode: 'width' | 'page' | 'manual') => {
    if (!pdfDoc || slots.length === 0) return;
    const prevHeight = pagesEl.scrollHeight || 1;
    const scrollRatio = root.scrollTop / prevHeight;

    fitMode = mode;
    scale = Math.max(0.25, Math.min(4.0, nextScale));
    updateZoomUI();
    applySlotSizes();

    // Restore proportional scroll position
    root.scrollTop = Math.round(scrollRatio * pagesEl.scrollHeight);
    scheduleVisibleUpdate();
  };

  // Search Logic (Ctrl+F)
  const updateSearchCount = () => {
    if (!searchQuery) {
      searchCount.textContent = '';
    } else if (searchMatches.length === 0) {
      searchCount.textContent = '0 / 0';
    } else {
      searchCount.textContent = `${activeMatchIdx + 1} / ${searchMatches.length}`;
    }
  };

  const jumpToMatch = (idx: number) => {
    if (searchMatches.length === 0) return;
    activeMatchIdx = ((idx % searchMatches.length) + searchMatches.length) % searchMatches.length;
    updateSearchCount();
    const match = searchMatches[activeMatchIdx];
    const slot = slots[match.pageNum - 1];
    if (slot) {
      root.scrollTo({ top: Math.max(0, slot.wrap.offsetTop - 24), behavior: 'smooth' });
      void renderSlot(slot).then(() => {
        for (const s of slots) applyHighlightsToSlot(s);
      });
    }
  };

  const runSearch = async (query: string) => {
    searchQuery = query.trim().toLowerCase();
    searchMatches = [];
    activeMatchIdx = -1;
    const myToken = ++searchToken;

    for (const s of slots) applyHighlightsToSlot(s);
    updateSearchCount();

    if (!searchQuery || !pdfDoc) return;
    searchCount.textContent = 'Searching…';

    for (let p = 1; p <= pdfDoc.numPages; p++) {
      if (disposed || myToken !== searchToken) return;

      let items = pageTextCache.get(p);
      if (!items) {
        try {
          const page = await pdfDoc.getPage(p);
          const tc = await page.getTextContent();
          items = tc.items.map((it) => ('str' in it ? it.str.toLowerCase() : ''));
          pageTextCache.set(p, items);
        } catch {
          items = [];
        }
      }

      for (let i = 0; i < items.length; i++) {
        if (items[i].includes(searchQuery)) {
          searchMatches.push({ pageNum: p, spanIndex: i });
        }
      }

      if (searchMatches.length > 0 && activeMatchIdx === -1) {
        activeMatchIdx = 0;
        jumpToMatch(0);
      }
      updateSearchCount();
    }

    if (disposed || myToken !== searchToken) return;
    updateSearchCount();
    for (const s of slots) applyHighlightsToSlot(s);
  };

  const openSearch = () => {
    searchBar.hidden = false;
    searchInput.focus();
    searchInput.select();
  };

  const closeSearch = () => {
    searchBar.hidden = true;
    searchQuery = '';
    searchMatches = [];
    activeMatchIdx = -1;
    ++searchToken;
    for (const s of slots) applyHighlightsToSlot(s);
    updateSearchCount();
  };

  let searchDebounce: number | null = null;
  searchInput.addEventListener('input', () => {
    if (searchDebounce !== null) window.clearTimeout(searchDebounce);
    searchDebounce = window.setTimeout(() => {
      void runSearch(searchInput.value);
    }, 180);
  });

  searchInput.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      if (e.shiftKey) {
        jumpToMatch(activeMatchIdx - 1);
      } else {
        jumpToMatch(activeMatchIdx + 1);
      }
    } else if (e.key === 'Escape') {
      e.preventDefault();
      closeSearch();
    }
  });

  prevMatchBtn.addEventListener('click', () => jumpToMatch(activeMatchIdx - 1));
  nextMatchBtn.addEventListener('click', () => jumpToMatch(activeMatchIdx + 1));
  closeSearchBtn.addEventListener('click', closeSearch);
  findBtn.addEventListener('click', openSearch);

  zoomOutBtn.addEventListener('click', () => setScale(scale / 1.2, 'manual'));
  zoomInBtn.addEventListener('click', () => setScale(scale * 1.2, 'manual'));
  fitWidthBtn.addEventListener('click', () => setScale(computeFitScale('width'), 'width'));
  fitPageBtn.addEventListener('click', () => setScale(computeFitScale('page'), 'page'));

  const onWheel = (e: WheelEvent) => {
    if (e.ctrlKey) {
      e.preventDefault();
      setScale(scale * (e.deltaY < 0 ? 1.12 : 1 / 1.12), 'manual');
    }
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.ctrlKey && e.key.toLowerCase() === 'f') {
      e.preventDefault();
      openSearch();
    } else if (e.ctrlKey && (e.key === '+' || e.key === '=')) {
      e.preventDefault();
      setScale(scale * 1.2, 'manual');
    } else if (e.ctrlKey && e.key === '-') {
      e.preventDefault();
      setScale(scale / 1.2, 'manual');
    } else if (e.ctrlKey && e.key === '0') {
      e.preventDefault();
      setScale(computeFitScale('width'), 'width');
    } else if (e.key === 'Escape' && !searchBar.hidden) {
      e.preventDefault();
      closeSearch();
    }
  };

  const onResize = () => {
    if (fitMode === 'width' || fitMode === 'page') {
      setScale(computeFitScale(fitMode), fitMode);
    } else {
      scheduleVisibleUpdate();
    }
  };

  root.addEventListener('scroll', scheduleVisibleUpdate, { passive: true });
  root.addEventListener('wheel', onWheel, { passive: false });
  window.addEventListener('keydown', onKeyDown);
  window.addEventListener('resize', onResize, { passive: true });

  // Load pdfjs-dist lazily from local Vite bundle (zero CDN / network calls)
  (async () => {
    try {
      const [mod, workerMod] = await Promise.all([
        import('pdfjs-dist'),
        import('pdfjs-dist/build/pdf.worker.min.mjs?url'),
      ]);
      if (disposed) return;

      pdfjsLib = mod;
      if (!workerInitialized) {
        pdfjsLib.GlobalWorkerOptions.workerSrc = workerMod.default;
        workerInitialized = true;
      }

      const url = convertFileSrc(`file/${meta.streamToken}`, 'glint');
      const loadingTask = pdfjsLib.getDocument({
        url,
        rangeChunkSize: 65536,
        disableRange: false,
        disableStream: false,
        disableAutoFetch: meta.fileSize > 16 * 1024 * 1024,
        isEvalSupported: false,
      });

      const doc = await loadingTask.promise;
      if (disposed) {
        await doc.destroy();
        return;
      }

      pdfDoc = doc;
      const firstPage = await doc.getPage(1);
      if (disposed) return;

      const baseVp = firstPage.getViewport({ scale: 1 });
      const frag = document.createDocumentFragment();
      slots = [];

      for (let p = 1; p <= doc.numPages; p++) {
        const wrap = document.createElement('div');
        wrap.className = 'pdf-page-wrap';
        slots.push({
          pageNum: p,
          wrap,
          canvas: null,
          textDiv: null,
          renderedScale: 0,
          baseWidth: baseVp.width,
          baseHeight: baseVp.height,
          rendering: false,
        });
        frag.appendChild(wrap);
      }

      pagesEl.appendChild(frag);
      scale = computeFitScale('width');
      updateZoomUI();
      applySlotSizes();
      updateVisiblePages();
    } catch (err: unknown) {
      if (disposed) return;
      const name = (err as { name?: string })?.name ?? '';
      const msg = (err as { message?: string })?.message ?? 'Could not parse PDF document.';
      if (name === 'PasswordException') {
        onError({
          kind: 'corrupt',
          title: 'Password-protected PDF',
          message: 'This PDF is encrypted with a password and cannot be opened without unlocking it.',
          canOpenDefault: true,
        });
      } else {
        onError({
          kind: 'corrupt',
          title: 'Could not open PDF document',
          message: msg,
          canOpenDefault: true,
        });
      }
    }
  })();

  return {
    dispose() {
      disposed = true;
      ++searchToken;
      if (scrollRaf !== null) cancelAnimationFrame(scrollRaf);
      if (searchDebounce !== null) window.clearTimeout(searchDebounce);
      root.removeEventListener('scroll', scheduleVisibleUpdate);
      root.removeEventListener('wheel', onWheel);
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('resize', onResize);
      for (const s of slots) unloadSlot(s);
      slots = [];
      pageTextCache.clear();
      if (pdfDoc) {
        const d = pdfDoc;
        pdfDoc = null;
        void d.destroy();
      }
    },
  };
}
