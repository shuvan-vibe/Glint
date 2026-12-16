const ROW_HEIGHT = 26;
const BLOCK_SIZE = 100;
const MAX_CACHED_BLOCKS = 40;
const MAX_SCROLL_HEIGHT = 12_000_000; // Safe below Chromium's ~16.7M px height cap
const GUTTER_WIDTH = 58;
const DEFAULT_COL_WIDTH = 150;
const MIN_COL_WIDTH = 56;
const MAX_AUTO_COL_WIDTH = 340;

export interface VirtualTableOptions {
  headers: string[];
  totalRows: number;
  initialRows?: string[][];
  fetchRows: (startRow: number, count: number) => Promise<{ rows: string[][]; colCount?: number }>;
  onError?: (err: unknown) => void;
}

export class VirtualTable {
  readonly element: HTMLElement;
  private headerWrap: HTMLElement;
  private headerRow: HTMLElement;
  private body: HTMLElement;
  private spacer: HTMLElement;
  private viewportLayer: HTMLElement;

  private headers: string[];
  private colWidths: number[] = [];
  private totalRows: number;
  private fetchRows: VirtualTableOptions['fetchRows'];
  private onError?: (err: unknown) => void;

  private blockCache = new Map<number, string[][]>();
  private inFlight = new Set<number>();
  private rafId: number | null = null;
  private disposed = false;

  constructor(options: VirtualTableOptions) {
    this.headers = [...options.headers];
    this.totalRows = options.totalRows;
    this.fetchRows = options.fetchRows;
    this.onError = options.onError;

    this.element = document.createElement('div');
    this.element.className = 'vt-root';

    this.headerWrap = document.createElement('div');
    this.headerWrap.className = 'vt-header-wrap';

    this.headerRow = document.createElement('div');
    this.headerRow.className = 'vt-header-row';
    this.headerWrap.appendChild(this.headerRow);

    this.body = document.createElement('div');
    this.body.className = 'vt-body';

    this.spacer = document.createElement('div');
    this.spacer.className = 'vt-spacer';

    this.viewportLayer = document.createElement('div');
    this.viewportLayer.className = 'vt-viewport-layer';
    this.spacer.appendChild(this.viewportLayer);
    this.body.appendChild(this.spacer);

    this.element.appendChild(this.headerWrap);
    this.element.appendChild(this.body);

    // Seed initial rows into block cache (zero extra IPC for initial viewport)
    if (options.initialRows && options.initialRows.length > 0) {
      let maxCols = this.headers.length;
      for (const r of options.initialRows) {
        if (r.length > maxCols) maxCols = r.length;
      }
      this.ensureColumnCount(maxCols, options.initialRows);
      for (let i = 0; i < options.initialRows.length; i += BLOCK_SIZE) {
        const blockIdx = Math.floor(i / BLOCK_SIZE);
        this.putCache(blockIdx, options.initialRows.slice(i, i + BLOCK_SIZE));
      }
    } else {
      this.ensureColumnCount(this.headers.length, []);
    }

    this.rebuildHeader();
    this.updateSpacerSize();

    this.body.addEventListener('scroll', this.handleScroll, { passive: true });
    window.addEventListener('resize', this.scheduleRender, { passive: true });

    this.scheduleRender();
  }

  public updateTotalRows(newTotal: number): void {
    if (this.disposed) return;
    if (newTotal !== this.totalRows) {
      this.totalRows = newTotal;
      this.updateSpacerSize();
      this.scheduleRender();
    }
  }

  public resetData(headers: string[], totalRows: number): void {
    if (this.disposed) return;
    this.headers = [...headers];
    this.colWidths = [];
    this.totalRows = totalRows;
    this.blockCache.clear();
    this.inFlight.clear();
    this.body.scrollTop = 0;
    this.body.scrollLeft = 0;
    this.headerWrap.scrollLeft = 0;
    this.ensureColumnCount(this.headers.length, []);
    this.rebuildHeader();
    this.updateSpacerSize();
    this.scheduleRender();
  }

  public dispose(): void {
    this.disposed = true;
    if (this.rafId !== null) {
      cancelAnimationFrame(this.rafId);
      this.rafId = null;
    }
    this.body.removeEventListener('scroll', this.handleScroll);
    window.removeEventListener('resize', this.scheduleRender);
    this.blockCache.clear();
    this.inFlight.clear();
  }

  private ensureColumnCount(count: number, sampleRows: string[][]): void {
    while (this.headers.length < count) {
      this.headers.push(`Col ${this.headers.length + 1}`);
    }
    while (this.colWidths.length < count) {
      const idx = this.colWidths.length;
      let maxLen = this.headers[idx]?.length ?? 6;
      const limit = Math.min(sampleRows.length, 40);
      for (let r = 0; r < limit; r++) {
        const cell = sampleRows[r]?.[idx];
        if (cell && cell.length > maxLen) {
          maxLen = cell.length;
        }
      }
      const estimated = Math.max(MIN_COL_WIDTH, Math.min(MAX_AUTO_COL_WIDTH, maxLen * 8 + 24));
      this.colWidths.push(sampleRows.length > 0 || this.headers[idx] ? estimated : DEFAULT_COL_WIDTH);
    }
  }

  private totalRowWidth(): number {
    let w = GUTTER_WIDTH;
    for (const cw of this.colWidths) w += cw;
    return w;
  }

  private rebuildHeader(): void {
    this.headerRow.innerHTML = '';
    const totalW = this.totalRowWidth();
    this.headerRow.style.width = `${totalW}px`;

    const gutter = document.createElement('div');
    gutter.className = 'vt-gutter';
    gutter.textContent = '#';
    this.headerRow.appendChild(gutter);

    for (let c = 0; c < this.headers.length; c++) {
      const cell = document.createElement('div');
      cell.className = 'vt-hcell';
      cell.style.width = `${this.colWidths[c]}px`;
      cell.title = this.headers[c];
      cell.textContent = this.headers[c];

      const resizer = document.createElement('div');
      resizer.className = 'vt-resizer';
      resizer.addEventListener('pointerdown', (e) => this.startColumnResize(e, c));
      cell.appendChild(resizer);

      this.headerRow.appendChild(cell);
    }
  }

  private startColumnResize(e: PointerEvent, colIndex: number): void {
    e.preventDefault();
    const startX = e.clientX;
    const startW = this.colWidths[colIndex];

    const onMove = (ev: PointerEvent) => {
      const nextW = Math.max(MIN_COL_WIDTH, Math.min(800, startW + (ev.clientX - startX)));
      this.colWidths[colIndex] = nextW;
      this.rebuildHeader();
      this.updateSpacerSize();
      this.render();
    };

    const onUp = () => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
    };

    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
  }

  private updateSpacerSize(): void {
    const virtualH = Math.max(ROW_HEIGHT, this.totalRows * ROW_HEIGHT);
    const clampedH = Math.min(virtualH, MAX_SCROLL_HEIGHT);
    this.spacer.style.height = `${clampedH}px`;
    this.spacer.style.width = `${this.totalRowWidth()}px`;
  }

  private handleScroll = (): void => {
    this.headerWrap.scrollLeft = this.body.scrollLeft;
    this.scheduleRender();
  };

  private scheduleRender = (): void => {
    if (this.rafId !== null || this.disposed) return;
    this.rafId = requestAnimationFrame(() => {
      this.rafId = null;
      this.render();
    });
  };

  private putCache(blockIdx: number, rows: string[][]): void {
    if (this.blockCache.has(blockIdx)) {
      this.blockCache.delete(blockIdx);
    }
    this.blockCache.set(blockIdx, rows);
    while (this.blockCache.size > MAX_CACHED_BLOCKS) {
      const oldest = this.blockCache.keys().next().value;
      if (oldest !== undefined) this.blockCache.delete(oldest);
    }
  }

  private requestBlock(blockIdx: number): void {
    if (this.blockCache.has(blockIdx) || this.inFlight.has(blockIdx) || this.disposed) return;
    this.inFlight.add(blockIdx);
    const startRow = blockIdx * BLOCK_SIZE;

    this.fetchRows(startRow, BLOCK_SIZE)
      .then((res) => {
        this.inFlight.delete(blockIdx);
        if (this.disposed) return;
        this.putCache(blockIdx, res.rows);
        if (res.colCount && res.colCount > this.colWidths.length) {
          this.ensureColumnCount(res.colCount, res.rows);
          this.rebuildHeader();
          this.updateSpacerSize();
        }
        this.scheduleRender();
      })
      .catch((err) => {
        this.inFlight.delete(blockIdx);
        if (!this.disposed && this.onError) {
          this.onError(err);
        }
      });
  }

  private render(): void {
    if (this.disposed) return;

    const viewportH = this.body.clientHeight || 500;
    const visibleCount = Math.ceil(viewportH / ROW_HEIGHT) + 4;

    if (this.totalRows === 0) {
      this.viewportLayer.innerHTML = '';
      return;
    }

    const virtualTotalH = this.totalRows * ROW_HEIGHT;
    let firstRow: number;
    let pixelOffset: number;

    if (virtualTotalH <= MAX_SCROLL_HEIGHT) {
      firstRow = Math.floor(this.body.scrollTop / ROW_HEIGHT);
      pixelOffset = -(this.body.scrollTop % ROW_HEIGHT);
    } else {
      const maxScrollTop = Math.max(1, MAX_SCROLL_HEIGHT - viewportH);
      const ratio = Math.max(0, Math.min(1, this.body.scrollTop / maxScrollTop));
      const maxFirst = Math.max(0, this.totalRows - Math.floor(viewportH / ROW_HEIGHT));
      firstRow = Math.floor(ratio * maxFirst);
      pixelOffset = 0;
    }

    const endRow = Math.min(this.totalRows, firstRow + visibleCount);

    // Trigger fetches for missing blocks
    const firstBlock = Math.floor(firstRow / BLOCK_SIZE);
    const lastBlock = Math.floor(Math.max(0, endRow - 1) / BLOCK_SIZE);
    for (let b = firstBlock; b <= lastBlock; b++) {
      this.requestBlock(b);
    }

    const frag = document.createDocumentFragment();
    const rowWidth = this.totalRowWidth();

    for (let r = firstRow; r < endRow; r++) {
      const rowEl = document.createElement('div');
      rowEl.className = 'vt-row';
      rowEl.style.width = `${rowWidth}px`;
      rowEl.style.transform = `translateY(${(r - firstRow) * ROW_HEIGHT + pixelOffset}px)`;

      const gutter = document.createElement('div');
      gutter.className = 'vt-gutter';
      gutter.textContent = String(r + 1);
      rowEl.appendChild(gutter);

      const block = this.blockCache.get(Math.floor(r / BLOCK_SIZE));
      const rowData = block?.[r % BLOCK_SIZE];

      for (let c = 0; c < this.colWidths.length; c++) {
        const cell = document.createElement('div');
        cell.className = 'vt-cell';
        cell.style.width = `${this.colWidths[c]}px`;
        if (rowData) {
          const val = rowData[c] ?? '';
          cell.textContent = val;
          if (val.length > 24) {
            cell.title = val;
          }
        } else {
          cell.textContent = '…';
        }
        rowEl.appendChild(cell);
      }

      frag.appendChild(rowEl);
    }

    this.viewportLayer.innerHTML = '';
    this.viewportLayer.style.height = `${viewportH}px`;
    this.viewportLayer.appendChild(frag);
  }
}
