import { invoke } from '@tauri-apps/api/core';
import type { DocxMeta, ViewerInstance } from '../types';

const SAFE_DATA_IMAGE_RE = /^data:image\/(png|jpeg|jpg|gif|webp|bmp);base64,[A-Za-z0-9+/=\s]+$/i;

function buildSrcdoc(sanitizedBody: string, isDark: boolean): string {
  const bg = isDark ? '#000000' : '#f2f2f7';
  const pageBg = isDark ? '#1c1c1e' : '#ffffff';
  const fg = isDark ? '#ffffff' : '#000000';
  const border = isDark ? 'rgba(84, 84, 88, 0.56)' : 'rgba(60, 60, 67, 0.18)';
  const muted = isDark ? 'rgba(235, 235, 245, 0.64)' : 'rgba(60, 60, 67, 0.73)';

  return `<!doctype html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline';">
<style>
  * { box-sizing: border-box; }
  html, body {
    margin: 0;
    padding: 0;
    background: ${bg};
    color: ${fg};
    font-family: -apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI Variable Text', 'Segoe UI', system-ui, sans-serif;
    font-size: 15px;
    line-height: 1.65;
    -webkit-font-smoothing: antialiased;
  }
  .page {
    max-width: 820px;
    margin: 24px auto 48px;
    padding: 44px 52px;
    background: ${pageBg};
    border: 0.5px solid ${border};
    border-radius: 14px;
    box-shadow: 0 2px 14px rgba(0,0,0,0.06);
    overflow-wrap: break-word;
  }
  h1, h2, h3, h4, h5, h6 { line-height: 1.3; margin-top: 1.4em; margin-bottom: 0.5em; }
  p { margin: 0 0 0.85em; }
  img { max-width: 100%; height: auto; }
  table { border-collapse: collapse; width: 100%; margin: 1em 0; }
  th, td { border: 1px solid ${border}; padding: 6px 10px; text-align: left; vertical-align: top; }
  blockquote { border-left: 3px solid ${border}; margin: 1em 0; padding-left: 14px; color: ${muted}; }
  pre, code { font-family: 'Cascadia Mono', Consolas, monospace; font-size: 0.92em; }
  a { color: inherit; text-decoration: underline; cursor: default; }
</style>
</head>
<body>
  <article class="page">${sanitizedBody}</article>
</body>
</html>`;
}

export function mountDocxViewer(
  container: HTMLElement,
  _controls: HTMLElement,
  _meta: DocxMeta,
  setStatusRight: (text: string) => void,
  onError: (err: unknown) => void
): ViewerInstance {
  let disposed = false;
  let sanitizedHtml = '';

  const root = document.createElement('div');
  root.className = 'docx-root';

  const banner = document.createElement('div');
  banner.className = 'info-banner';
  banner.textContent =
    'Read-only preview — complex layouts, floating elements, headers/footers, and custom fonts may differ from Microsoft Word.';

  const iframe = document.createElement('iframe');
  iframe.className = 'docx-frame';
  // Empty sandbox: disables scripts, same-origin access, forms, popups, top navigation
  iframe.setAttribute('sandbox', '');
  iframe.setAttribute('referrerpolicy', 'no-referrer');

  root.appendChild(banner);
  root.appendChild(iframe);
  container.appendChild(root);

  setStatusRight('Converting DOCX…');

  (async () => {
    try {
      const [rawBuffer, mammothMod, purifyMod] = await Promise.all([
        invoke<ArrayBuffer>('get_docx_bytes'),
        import('mammoth/mammoth.browser'),
        import('dompurify'),
      ]);

      if (disposed) return;

      const mammoth = mammothMod.default ?? mammothMod;
      const DOMPurify = purifyMod.default ?? purifyMod;

      const arrayBuffer =
        rawBuffer instanceof ArrayBuffer ? rawBuffer : new Uint8Array(rawBuffer).buffer;

      const result = await mammoth.convertToHtml(
        { arrayBuffer },
        {
          convertImage: mammoth.images.imgElement(async (image: {
            contentType: string;
            readAsBase64String: () => Promise<string>;
          }) => {
            const ct = (image.contentType || '').toLowerCase();
            // Block embedded SVGs or non-raster images from DOCX payloads
            if (!['image/png', 'image/jpeg', 'image/jpg', 'image/gif', 'image/webp', 'image/bmp'].includes(ct)) {
              return { src: '' };
            }
            const b64 = await image.readAsBase64String();
            return { src: `data:${ct};base64,${b64}` };
          }),
        }
      );

      if (disposed) return;

      const hook = (node: Element) => {
        if (node.tagName === 'IMG') {
          const src = node.getAttribute('src') ?? '';
          if (!SAFE_DATA_IMAGE_RE.test(src)) {
            node.removeAttribute('src');
          }
        }
        if (node.tagName === 'A') {
          // Neutralize external links so sandboxed document cannot trigger navigation
          node.removeAttribute('href');
          node.removeAttribute('target');
        }
      };

      DOMPurify.addHook('afterSanitizeAttributes', hook);
      try {
        sanitizedHtml = DOMPurify.sanitize(result.value || '<p><em>(Empty document)</em></p>', {
          FORBID_TAGS: [
            'script',
            'style',
            'iframe',
            'object',
            'embed',
            'form',
            'input',
            'button',
            'meta',
            'link',
            'base',
            'svg',
          ],
          FORBID_ATTR: ['style', 'onerror', 'onload', 'onclick', 'onmouseover', 'srcset'],
          ALLOW_DATA_ATTR: false,
        });
      } finally {
        DOMPurify.removeHook('afterSanitizeAttributes');
      }

      const isDark = window.matchMedia('(prefers-color-scheme: dark)').matches;
      iframe.srcdoc = buildSrcdoc(sanitizedHtml, isDark);
      setStatusRight('DOCX • Sanitized sandbox preview');
    } catch (err) {
      if (!disposed) {
        onError({
          kind: 'corrupt',
          title: 'Could not render DOCX document',
          message:
            err instanceof Error
              ? err.message
              : 'The DOCX file could not be parsed. It may be corrupted or encrypted.',
          canOpenDefault: true,
        });
      }
    }
  })();

  return {
    onThemeChange(isDark: boolean) {
      if (!disposed && sanitizedHtml) {
        iframe.srcdoc = buildSrcdoc(sanitizedHtml, isDark);
      }
    },
    dispose() {
      disposed = true;
      iframe.srcdoc = '';
    },
  };
}
