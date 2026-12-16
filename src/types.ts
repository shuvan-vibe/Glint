export interface ViewerError {
  kind:
    | 'not_found'
    | 'locked'
    | 'permission_denied'
    | 'corrupt'
    | 'too_large'
    | 'unsupported'
    | 'plugin_error'
    | 'io_error';
  title: string;
  message: string;
  fileName: string | null;
  fileSize: number | null;
  fileType: string | null;
  canOpenDefault: boolean;
}

export interface FolderNavInfo {
  currentIndex: number;
  total: number;
  prevPath: string | null;
  nextPath: string | null;
}

export interface PdfMeta {
  kind: 'pdf';
  fileSize: number;
  streamToken: string;
}

export interface CsvOpenResult {
  kind: 'csv';
  docId: number;
  fileSize: number;
  encoding: string;
  delimiter: string;
  headers: string[];
  initialRows: string[][];
  totalRows: number;
  indexingDone: boolean;
}

export interface CsvIndexProgress {
  docId: number;
  totalRows: number;
  bytesRead: number;
  fileSize: number;
  done: boolean;
}

export interface CsvRowsResponse {
  startRow: number;
  rows: string[][];
  totalRows: number;
  colCount: number;
}

export interface SpreadsheetOpenResult {
  kind: 'spreadsheet';
  docId: number;
  fileSize: number;
  sheetNames: string[];
  activeSheetIndex: number;
  headers: string[];
  totalRows: number;
  colCount: number;
}

export interface SheetRowsResponse {
  sheetIndex: number;
  startRow: number;
  rows: string[][];
  totalRows: number;
  colCount: number;
}

export interface DocxMeta {
  kind: 'docx';
  fileSize: number;
}

export interface TextLine {
  lineNumber: number | null;
  text: string;
}

export interface TextOpenResult {
  kind: 'text';
  docId: number;
  fileSize: number;
  encoding: string;
  totalSegments: number;
  initialLines: TextLine[];
  indexingDone: boolean;
}

export interface TextIndexProgress {
  docId: number;
  totalSegments: number;
  bytesRead: number;
  fileSize: number;
  done: boolean;
}

export interface TextLinesResponse {
  startSegment: number;
  lines: TextLine[];
  totalSegments: number;
}

export interface ImageMeta {
  kind: 'image';
  fileSize: number;
  mimeType: string;
  isSvg: boolean;
  streamToken: string | null;
  svgText: string | null;
}

export interface PluginRendererMeta {
  kind: 'pluginrenderer';
  pluginName: string;
  htmlEntry: string;
  fileName: string;
  fileSize: number;
}

export type OpenPayload =
  | PdfMeta
  | CsvOpenResult
  | SpreadsheetOpenResult
  | DocxMeta
  | TextOpenResult
  | ImageMeta
  | PluginRendererMeta;

export interface OpenFileResponse {
  path: string;
  fileName: string;
  fileSize: number;
  extension: string;
  nav: FolderNavInfo;
  payload: OpenPayload;
}

export interface ViewerInstance {
  dispose(): void;
  onThemeChange?(isDark: boolean): void;
}

export function formatBytes(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined) return 'Unknown';
  if (bytes < 1024) return `${bytes} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let val = bytes / 1024;
  let u = 0;
  while (val >= 1024 && u < units.length - 1) {
    val /= 1024;
    u++;
  }
  return `${val.toFixed(val >= 100 ? 0 : val >= 10 ? 1 : 2)} ${units[u]}`;
}
