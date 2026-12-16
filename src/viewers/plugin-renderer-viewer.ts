import { invoke } from '@tauri-apps/api/core';
import { formatBytes, type ViewerInstance } from '../types';

export interface PluginRendererData {
  pluginName: string;
  htmlEntry: string;
  fileName: string;
  fileSize: number;
}

const CSP_META_TAG =
  '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; script-src \'unsafe-inline\'; style-src \'unsafe-inline\'; img-src data: blob:;">';

function injectCsp(htmlEntry: string): string {
  const headOpenRe = /<head\b[^>]*>/i;
  if (headOpenRe.test(htmlEntry)) {
    return htmlEntry.replace(headOpenRe, (match) => `${match}\n${CSP_META_TAG}`);
  }

  const htmlOpenRe = /<html\b[^>]*>/i;
  if (htmlOpenRe.test(htmlEntry)) {
    return htmlEntry.replace(htmlOpenRe, (match) => `${match}\n<head>\n${CSP_META_TAG}\n</head>`);
  }

  return `<!doctype html>\n<html lang="en">\n<head>\n<meta charset="UTF-8">\n${CSP_META_TAG}\n</head>\n<body>\n${htmlEntry}\n</body>\n</html>`;
}

function toArrayBuffer(raw: ArrayBuffer | Uint8Array | number[]): ArrayBuffer {
  if (raw instanceof ArrayBuffer) {
    return raw;
  }
  const bytes = raw instanceof Uint8Array ? raw : new Uint8Array(raw);
  const copy = new Uint8Array(bytes.byteLength);
  copy.set(bytes);
  return copy.buffer;
}

export function mountPluginRendererViewer(
  container: HTMLElement,
  _controls: HTMLElement,
  data: PluginRendererData,
  setStatusRight: (text: string) => void,
  onError: (err: unknown) => void
): ViewerInstance {
  let disposed = false;

  const root = document.createElement('div');
  root.className = 'plugin-renderer-root';
  root.style.display = 'flex';
  root.style.flexDirection = 'column';
  root.style.flex = '1';
  root.style.minHeight = '0';

  const iframe = document.createElement('iframe');
  iframe.className = 'plugin-renderer-frame';
  // Strictly sandboxed: allow-scripts ONLY (no allow-same-origin, forms, popups, or top-navigation)
  iframe.setAttribute('sandbox', 'allow-scripts');
  iframe.setAttribute('referrerpolicy', 'no-referrer');
  iframe.title = `${data.pluginName} preview: ${data.fileName}`;
  iframe.style.flex = '1';
  iframe.style.width = '100%';
  iframe.style.border = '0';
  iframe.style.background = 'var(--bg-grouped)';

  root.appendChild(iframe);
  container.appendChild(root);

  const handleMessage = (event: MessageEvent): void => {
    if (disposed || event.source !== iframe.contentWindow) return;
    const msg = event.data as { type?: unknown; message?: unknown } | null;
    if (msg && typeof msg === 'object' && msg.type === 'glint:error') {
      onError({
        kind: 'corrupt',
        title: `${data.pluginName} could not render file`,
        message:
          typeof msg.message === 'string' && msg.message.trim()
            ? msg.message
            : 'The plugin renderer reported an error while displaying this file.',
        fileName: data.fileName,
        fileSize: data.fileSize,
        fileType: data.pluginName,
        canOpenDefault: true,
      });
    }
  };

  window.addEventListener('message', handleMessage);
  setStatusRight(`Loading ${data.pluginName}…`);

  (async () => {
    try {
      const rawBuffer = await invoke<ArrayBuffer>('get_plugin_file_bytes');
      if (disposed) return;

      const arrayBuffer = toArrayBuffer(rawBuffer);

      iframe.onload = () => {
        if (disposed) return;
        const win = iframe.contentWindow;
        if (!win) return;

        win.postMessage(
          {
            type: 'glint:file',
            fileName: data.fileName,
            bytes: arrayBuffer,
          },
          '*'
        );

        const isDark = window.matchMedia('(prefers-color-scheme: dark)').matches;
        win.postMessage({ type: 'glint:theme', isDark }, '*');

        setStatusRight(`${data.pluginName} • ${formatBytes(data.fileSize)} • Sandboxed plugin`);
      };

      iframe.srcdoc = injectCsp(data.htmlEntry);
    } catch (err) {
      if (!disposed) {
        onError({
          kind: 'io_error',
          title: `Could not open with ${data.pluginName}`,
          message:
            err instanceof Error
              ? err.message
              : 'Failed to load file bytes for the plugin renderer.',
          fileName: data.fileName,
          fileSize: data.fileSize,
          fileType: data.pluginName,
          canOpenDefault: true,
        });
      }
    }
  })();

  return {
    onThemeChange(isDark: boolean) {
      if (!disposed) {
        iframe.contentWindow?.postMessage({ type: 'glint:theme', isDark }, '*');
      }
    },
    dispose() {
      disposed = true;
      window.removeEventListener('message', handleMessage);
      iframe.onload = null;
      iframe.srcdoc = '';
      root.remove();
    },
  };
}
