import { execSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const pkg = JSON.parse(fs.readFileSync(path.resolve('package.json'), 'utf8'));
const version = pkg.version;

console.log('1/3 Building libreoffice-convert plugin binary...');
const pluginDstDir = path.resolve('plugins/libreoffice-convert');
fs.mkdirSync(pluginDstDir, { recursive: true });
execSync(
  `rustc -O -C strip=symbols "${path.resolve('src-tauri/src/bin/libreoffice_convert.rs')}" -o "${path.join(pluginDstDir, 'libreoffice-convert.exe')}"`,
  { stdio: 'inherit' }
);

console.log(`2/3 Building Glint v${version} (NSIS installer + portable build)...`);
execSync('npx.cmd tauri build', { stdio: 'inherit' });

console.log('3/3 Collecting release artifacts...');
const releaseDir = path.resolve('release');
const portableDir = path.join(releaseDir, `Glint_${version}_x64-portable`);
const portablePluginDir = path.join(portableDir, 'plugins', 'libreoffice-convert');
fs.mkdirSync(portablePluginDir, { recursive: true });

const portableSrc = path.resolve('src-tauri/target/release/glint.exe');
const portableDst = path.join(portableDir, 'Glint.exe');
fs.copyFileSync(portableSrc, portableDst);

fs.copyFileSync(
  path.join(pluginDstDir, 'plugin.json'),
  path.join(portablePluginDir, 'plugin.json')
);
fs.copyFileSync(
  path.join(pluginDstDir, 'libreoffice-convert.exe'),
  path.join(portablePluginDir, 'libreoffice-convert.exe')
);

// When built with the windows-gnu toolchain, WebView2Loader.dll is dynamically linked
const loaderSrc = path.resolve('src-tauri/target/release/WebView2Loader.dll');
let hasLoader = false;
if (fs.existsSync(loaderSrc)) {
  fs.copyFileSync(loaderSrc, path.join(portableDir, 'WebView2Loader.dll'));
  hasLoader = true;
}

const nsisDir = path.resolve('src-tauri/target/release/bundle/nsis');
let nsisDst = null;
if (fs.existsSync(nsisDir)) {
  const setupFile = fs.readdirSync(nsisDir).find((f) => f.endsWith('-setup.exe'));
  if (setupFile) {
    nsisDst = path.join(releaseDir, setupFile);
    fs.copyFileSync(path.join(nsisDir, setupFile), nsisDst);
  }
}

const fmtMb = (p) => `${(fs.statSync(p).size / (1024 * 1024)).toFixed(2)} MB`;

console.log('\nRelease artifacts ready:');
console.log(`  Portable Dir : ${portableDir}`);
console.log(`    - Glint.exe (${fmtMb(portableDst)})`);
if (hasLoader) {
  console.log(
    `    - WebView2Loader.dll (${fmtMb(path.join(portableDir, 'WebView2Loader.dll'))}) [required for GNU builds; MSVC links statically]`
  );
}
console.log(
  `    - plugins/libreoffice-convert/libreoffice-convert.exe (${fmtMb(path.join(portablePluginDir, 'libreoffice-convert.exe'))})`
);
if (nsisDst) {
  console.log(`  NSIS Setup   : ${nsisDst} (${fmtMb(nsisDst)})`);
}
