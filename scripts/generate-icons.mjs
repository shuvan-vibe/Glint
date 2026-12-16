import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';

const outDir = path.resolve('src-tauri/icons');
fs.mkdirSync(outDir, { recursive: true });

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) {
    c ^= buf[i];
    for (let k = 0; k < 8; k++) {
      c = (c >>> 1) ^ (0xedb88320 & -(c & 1));
    }
  }
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const t = Buffer.from(type, 'ascii');
  const body = Buffer.concat([t, data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body), 0);
  return Buffer.concat([len, body, crc]);
}

function renderGlintRgba(size) {
  const raw = Buffer.alloc(size * (size * 4 + 1));
  const cx = size * 0.5;
  const cy = size * 0.5;
  const r = size * 0.44;
  const corner = size * 0.22;

  for (let y = 0; y < size; y++) {
    const rowOff = y * (size * 4 + 1);
    raw[rowOff] = 0; // filter None
    for (let x = 0; x < size; x++) {
      const px = rowOff + 1 + x * 4;
      const dx = Math.abs(x + 0.5 - cx) - (r - corner);
      const dy = Math.abs(y + 0.5 - cy) - (r - corner);
      const dist =
        Math.hypot(Math.max(dx, 0), Math.max(dy, 0)) +
        Math.min(Math.max(dx, dy), 0) -
        corner;

      const alphaMask = Math.max(0, Math.min(1, 0.5 - dist));
      if (alphaMask <= 0) {
        raw[px] = 0;
        raw[px + 1] = 0;
        raw[px + 2] = 0;
        raw[px + 3] = 0;
        continue;
      }

      // Smooth slate-blue gradient background
      const t = (x + y) / (2 * size);
      let rr = Math.round(28 + t * 24);
      let gg = Math.round(92 + t * 44);
      let bb = Math.round(212 + t * 28);

      // Draw a crisp geometric 4-point "glint" sparkle in the center
      const nx = (x + 0.5 - cx) / (size * 0.30);
      const ny = (y + 0.5 - cy) / (size * 0.30);
      const starDist = Math.pow(Math.abs(nx), 0.62) + Math.pow(Math.abs(ny), 0.62) - 1.0;
      const starMask = Math.max(0, Math.min(1, (-starDist) * size * 0.14));

      rr = Math.round(rr + (255 - rr) * starMask);
      gg = Math.round(gg + (255 - gg) * starMask);
      bb = Math.round(bb + (255 - bb) * starMask);

      raw[px] = rr;
      raw[px + 1] = gg;
      raw[px + 2] = bb;
      raw[px + 3] = Math.round(alphaMask * 255);
    }
  }
  return raw;
}

function encodePng(size) {
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(size, 0);
  ihdr.writeUInt32BE(size, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  const compressed = zlib.deflateSync(renderGlintRgba(size), { level: 9 });
  return Buffer.concat([
    sig,
    pngChunk('IHDR', ihdr),
    pngChunk('IDAT', compressed),
    pngChunk('IEND', Buffer.alloc(0)),
  ]);
}

function encodeIco(pngBuffers) {
  // Modern Windows ICO supports embedded PNG frames directly
  const count = pngBuffers.length;
  const header = Buffer.alloc(6);
  header.writeUInt16LE(0, 0);
  header.writeUInt16LE(1, 2); // ICO
  header.writeUInt16LE(count, 4);

  let offset = 6 + count * 16;
  const entries = [];
  for (const { size, buf } of pngBuffers) {
    const entry = Buffer.alloc(16);
    entry[0] = size >= 256 ? 0 : size;
    entry[1] = size >= 256 ? 0 : size;
    entry[2] = 0;
    entry[3] = 0;
    entry.writeUInt16LE(1, 4);
    entry.writeUInt16LE(32, 6);
    entry.writeUInt32LE(buf.length, 8);
    entry.writeUInt32LE(offset, 12);
    offset += buf.length;
    entries.push(entry);
  }
  return Buffer.concat([header, ...entries, ...pngBuffers.map((p) => p.buf)]);
}

const p16 = encodePng(16);
const p32 = encodePng(32);
const p48 = encodePng(48);
const p128 = encodePng(128);
const p256 = encodePng(256);

fs.writeFileSync(path.join(outDir, '32x32.png'), p32);
fs.writeFileSync(path.join(outDir, '128x128.png'), p128);
fs.writeFileSync(path.join(outDir, '128x128@2x.png'), p256);
fs.writeFileSync(
  path.join(outDir, 'icon.ico'),
  encodeIco([
    { size: 16, buf: p16 },
    { size: 32, buf: p32 },
    { size: 48, buf: p48 },
    { size: 256, buf: p256 },
  ])
);

console.log('Generated Glint icons in src-tauri/icons');
