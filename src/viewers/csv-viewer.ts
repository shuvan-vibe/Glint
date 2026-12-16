import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { VirtualTable } from '../components/virtual-table';
import type {
  CsvIndexProgress,
  CsvOpenResult,
  CsvRowsResponse,
  ViewerInstance,
} from '../types';

export function mountCsvViewer(
  container: HTMLElement,
  _controls: HTMLElement,
  data: CsvOpenResult,
  setStatusRight: (text: string) => void,
  onError: (err: unknown) => void
): ViewerInstance {
  let totalRows = data.totalRows;
  let indexingDone = data.indexingDone;

  const updateStatus = (bytesRead?: number) => {
    const rowStr = totalRows.toLocaleString();
    const prog =
      !indexingDone && bytesRead !== undefined && data.fileSize > 0
        ? ` (indexing ${Math.min(99, Math.round((bytesRead / data.fileSize) * 100))}%…)`
        : !indexingDone
          ? ' (indexing…)'
          : '';
    setStatusRight(
      `${data.encoding} • ${data.delimiter} • ${data.headers.length} cols • ${rowStr} rows${prog}`
    );
  };

  const table = new VirtualTable({
    headers: data.headers.length > 0 ? data.headers : ['Column 1'],
    totalRows: data.totalRows,
    initialRows: data.initialRows,
    fetchRows: async (startRow, count) => {
      const res = await invoke<CsvRowsResponse>('get_csv_rows', {
        docId: data.docId,
        startRow,
        count,
      });
      return { rows: res.rows, colCount: res.colCount };
    },
    onError,
  });

  container.appendChild(table.element);
  updateStatus();

  let unlisten: UnlistenFn | null = null;
  let disposed = false;

  if (!indexingDone) {
    listen<CsvIndexProgress>('csv-index-progress', (event) => {
      if (disposed || event.payload.docId !== data.docId) return;
      totalRows = event.payload.totalRows;
      indexingDone = event.payload.done;
      table.updateTotalRows(totalRows);
      updateStatus(event.payload.bytesRead);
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
      if (unlisten) {
        unlisten();
        unlisten = null;
      }
      table.dispose();
    },
  };
}
