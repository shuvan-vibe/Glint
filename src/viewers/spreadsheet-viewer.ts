import { invoke } from '@tauri-apps/api/core';
import { VirtualTable } from '../components/virtual-table';
import type {
  SheetRowsResponse,
  SpreadsheetOpenResult,
  ViewerInstance,
} from '../types';

export function mountSpreadsheetViewer(
  container: HTMLElement,
  _controls: HTMLElement,
  data: SpreadsheetOpenResult,
  setStatusRight: (text: string) => void,
  onError: (err: unknown) => void
): ViewerInstance {
  let activeIndex = data.activeSheetIndex;
  let disposed = false;

  const updateStatus = (meta: SpreadsheetOpenResult) => {
    const sheetName = meta.sheetNames[meta.activeSheetIndex] ?? '';
    setStatusRight(
      `Sheet "${sheetName}" (${meta.activeSheetIndex + 1}/${meta.sheetNames.length}) • ${meta.colCount} cols • ${meta.totalRows.toLocaleString()} rows • Values only`
    );
  };

  const table = new VirtualTable({
    headers: data.headers.length > 0 ? data.headers : ['A'],
    totalRows: data.totalRows,
    fetchRows: async (startRow, count) => {
      const res = await invoke<SheetRowsResponse>('get_sheet_rows', {
        docId: data.docId,
        startRow,
        count,
      });
      return { rows: res.rows, colCount: res.colCount };
    },
    onError,
  });

  container.appendChild(table.element);

  // Sheet Tabs Bar
  const tabsBar = document.createElement('div');
  tabsBar.className = 'sheet-tabs';

  const tabButtons: HTMLButtonElement[] = [];

  data.sheetNames.forEach((name, index) => {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = index === activeIndex ? 'sheet-tab active' : 'sheet-tab';
    btn.textContent = name;
    btn.addEventListener('click', async () => {
      if (disposed || index === activeIndex) return;
      try {
        const nextMeta = await invoke<SpreadsheetOpenResult>('select_sheet', {
          docId: data.docId,
          sheetIndex: index,
        });
        if (disposed) return;
        activeIndex = nextMeta.activeSheetIndex;
        tabButtons.forEach((b, i) => b.classList.toggle('active', i === activeIndex));
        table.resetData(
          nextMeta.headers.length > 0 ? nextMeta.headers : ['A'],
          nextMeta.totalRows
        );
        updateStatus(nextMeta);
      } catch (err) {
        onError(err);
      }
    });
    tabButtons.push(btn);
    tabsBar.appendChild(btn);
  });

  container.appendChild(tabsBar);
  updateStatus(data);

  return {
    dispose() {
      disposed = true;
      table.dispose();
    },
  };
}
