import { convertFileSrc } from '@tauri-apps/api/core';
import type { ImageMeta, ViewerInstance } from '../types';

export function mountImageViewer(
  container: HTMLElement,
  controls: HTMLElement,
  meta: ImageMeta,
  setStatusRight: (text: string) => void,
  onError: (err: unknown) => void
): ViewerInstance {
  let disposed = false;
  let blobUrl: string | null = null;
  let naturalW = 0;
  let naturalH = 0;
  let scale = 1;
  let tx = 0;
  let ty = 0;
  let fitMode = true;
  let dragging = false;
  let dragStartX = 0;
  let dragStartY = 0;
  let dragOriginX = 0;
  let dragOriginY = 0;

  // Toolbar controls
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

  const seg = document.createElement('div');
  seg.className = 'segmented';
  seg.setAttribute('role', 'group');
  seg.setAttribute('aria-label', 'Image Zoom Mode');

  const fitBtn = document.createElement('button');
  fitBtn.type = 'button';
  fitBtn.setAttribute('aria-pressed', 'true');
  fitBtn.textContent = 'Fit';

  const actualBtn = document.createElement('button');
  actualBtn.type = 'button';
  actualBtn.setAttribute('aria-pressed', 'false');
  actualBtn.textContent = '100%';

  seg.append(fitBtn, actualBtn);
  controls.append(zoomOutBtn, zoomLabel, zoomInBtn, seg);

  const root = document.createElement('div');
  root.className = 'img-root';

  const stage = document.createElement('div');
  stage.className = 'img-stage';

  const img = document.createElement('img');
  img.draggable = false;
  img.alt = '';
  stage.appendChild(img);
  root.appendChild(stage);
  container.appendChild(root);

  const applyTransform = () => {
    stage.style.transform = `translate(${tx}px, ${ty}px) scale(${scale})`;
    img.classList.toggle('pixelated', scale >= 2.0);
    const pct = Math.round(scale * 100);
    zoomLabel.textContent = `${pct}%`;
    fitBtn.setAttribute('aria-pressed', String(fitMode));
    actualBtn.setAttribute('aria-pressed', String(!fitMode && pct === 100));
    if (naturalW > 0 && naturalH > 0) {
      setStatusRight(`${naturalW} × ${naturalH} px • ${pct}% • ${meta.mimeType}`);
    }
  };

  const applyFit = () => {
    if (!naturalW || !naturalH) return;
    fitMode = true;
    const pad = 32;
    const vw = Math.max(100, root.clientWidth - pad);
    const vh = Math.max(100, root.clientHeight - pad);
    scale = Math.min(1, vw / naturalW, vh / naturalH);
    // For tiny icons (e.g. 16x16 or 32x32), show at crisp 100% rather than shrinking
    if (naturalW <= vw && naturalH <= vh) {
      scale = 1;
    }
    tx = (root.clientWidth - naturalW * scale) / 2;
    ty = (root.clientHeight - naturalH * scale) / 2;
    applyTransform();
  };

  const applyActual = () => {
    if (!naturalW || !naturalH) return;
    fitMode = false;
    scale = 1;
    tx = (root.clientWidth - naturalW) / 2;
    ty = (root.clientHeight - naturalH) / 2;
    applyTransform();
  };

  const zoomAt = (factor: number, clientX: number, clientY: number) => {
    if (!naturalW || !naturalH) return;
    fitMode = false;
    const rect = root.getBoundingClientRect();
    const cx = clientX - rect.left;
    const cy = clientY - rect.top;
    const prevScale = scale;
    scale = Math.max(0.05, Math.min(32, scale * factor));
    const ratio = scale / prevScale;
    tx = cx - (cx - tx) * ratio;
    ty = cy - (cy - ty) * ratio;
    applyTransform();
  };

  const zoomCenter = (factor: number) => {
    const rect = root.getBoundingClientRect();
    zoomAt(factor, rect.left + rect.width / 2, rect.top + rect.height / 2);
  };

  const onWheel = (e: WheelEvent) => {
    e.preventDefault();
    const factor = e.deltaY < 0 ? 1.15 : 1 / 1.15;
    zoomAt(factor, e.clientX, e.clientY);
  };

  const onPointerDown = (e: PointerEvent) => {
    if (e.button !== 0) return;
    dragging = true;
    root.classList.add('dragging');
    root.setPointerCapture(e.pointerId);
    dragStartX = e.clientX;
    dragStartY = e.clientY;
    dragOriginX = tx;
    dragOriginY = ty;
  };

  const onPointerMove = (e: PointerEvent) => {
    if (!dragging) return;
    fitMode = false;
    tx = dragOriginX + (e.clientX - dragStartX);
    ty = dragOriginY + (e.clientY - dragStartY);
    applyTransform();
  };

  const onPointerUp = (e: PointerEvent) => {
    if (!dragging) return;
    dragging = false;
    root.classList.remove('dragging');
    if (root.hasPointerCapture(e.pointerId)) {
      root.releasePointerCapture(e.pointerId);
    }
  };

  const onResize = () => {
    if (fitMode) applyFit();
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.ctrlKey && (e.key === '+' || e.key === '=')) {
      e.preventDefault();
      zoomCenter(1.25);
    } else if (e.ctrlKey && e.key === '-') {
      e.preventDefault();
      zoomCenter(0.8);
    } else if (e.ctrlKey && e.key === '0') {
      e.preventDefault();
      applyFit();
    }
  };

  zoomOutBtn.addEventListener('click', () => zoomCenter(0.8));
  zoomInBtn.addEventListener('click', () => zoomCenter(1.25));
  fitBtn.addEventListener('click', applyFit);
  actualBtn.addEventListener('click', applyActual);
  root.addEventListener('wheel', onWheel, { passive: false });
  root.addEventListener('pointerdown', onPointerDown);
  root.addEventListener('pointermove', onPointerMove);
  root.addEventListener('pointerup', onPointerUp);
  root.addEventListener('pointercancel', onPointerUp);
  window.addEventListener('resize', onResize, { passive: true });
  window.addEventListener('keydown', onKeyDown);

  img.addEventListener('load', () => {
    if (disposed) return;
    naturalW = img.naturalWidth || 300;
    naturalH = img.naturalHeight || 300;
    applyFit();
  });

  img.addEventListener('error', () => {
    if (!disposed) {
      onError({
        kind: 'corrupt',
        title: 'Could not decode image',
        message: 'The image file appears to be damaged or uses an unsupported variant.',
        canOpenDefault: true,
      });
    }
  });

  if (meta.isSvg && meta.svgText !== null) {
    (async () => {
      try {
        const purifyMod = await import('dompurify');
        if (disposed) return;
        const DOMPurify = purifyMod.default ?? purifyMod;
        DOMPurify.addHook('afterSanitizeAttributes', (node: Element) => {
          for (const attr of ['href', 'xlink:href', 'src']) {
            const val = node.getAttribute(attr);
            if (val && !val.startsWith('#') && !val.startsWith('data:image/')) {
              node.removeAttribute(attr);
            }
          }
        });
        let cleanSvg: string;
        try {
          cleanSvg = DOMPurify.sanitize(meta.svgText!, {
            USE_PROFILES: { svg: true, svgFilters: true },
            FORBID_TAGS: ['script', 'foreignObject'],
          });
        } finally {
          DOMPurify.removeHook('afterSanitizeAttributes');
        }
        const blob = new Blob([cleanSvg], { type: 'image/svg+xml' });
        blobUrl = URL.createObjectURL(blob);
        img.src = blobUrl;
      } catch (err) {
        if (!disposed) onError(err);
      }
    })();
  } else if (meta.streamToken) {
    img.src = convertFileSrc(`file/${meta.streamToken}`, 'glint');
  }

  return {
    dispose() {
      disposed = true;
      root.removeEventListener('wheel', onWheel);
      root.removeEventListener('pointerdown', onPointerDown);
      root.removeEventListener('pointermove', onPointerMove);
      root.removeEventListener('pointerup', onPointerUp);
      root.removeEventListener('pointercancel', onPointerUp);
      window.removeEventListener('resize', onResize);
      window.removeEventListener('keydown', onKeyDown);
      img.src = '';
      if (blobUrl) {
        URL.revokeObjectURL(blobUrl);
        blobUrl = null;
      }
    },
  };
}
