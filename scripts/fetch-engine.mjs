// The broadcast engine of the Rust version, for Windows: what it uses of OBS Studio's own build, and Trigglow Dynamic
// Delay's core from the plugin's release. Each is pinned to a version and its SHA-256.
// Usage: node scripts/fetch-engine.mjs [folder]     (vendor/engine if not said)
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

const PARTS = [
  {
    url: 'https://cdn-fastly.obsproject.com/downloads/OBS-Studio-32.1.0-Windows-x64.zip',
    sha256: '7c742f250dc1355ca4a7ccfbcd07a1b63f53ea46f4e052bce2426d8d324ee90d',
  },
  {
    url: 'https://github.com/TrigglowStudios/trigglow-dynamic-delay/releases/download/1.1.1/obs-trigglow-dynamic-delay-1.1.1-windows-x64-studio-core.zip',
    sha256: '0b29a804cbaf587d8c04fad1cac981d021bca451dfb767c759d989f0021bc1d9',
  },
];

// The plugins the engine loads (MODULES in crates/engine/src/lib.rs).
const MODULES = 'coreaudio-encoder image-source nv-filters obs-browser obs-ffmpeg obs-filters obs-nvenc obs-outputs obs-qsv11 obs-text obs-transitions obs-trigglow-dynamic-delay-core obs-x264 rtmp-services win-capture win-dshow win-wasapi'.split(' ');
// Of OBS's own program: its window and scripts, and drawing with OpenGL, aren't used. obs-browser needs some of Qt.
const NOT_NEEDED = /^bin\/64bit\/(obs64\.exe|obs-scripting\.dll|lua51\.dll|libobs-opengl\.dll|datachannel\.dll|Qt6(Network|Svg|Xml)\.dll|\w+\/.*)$/;
const LANGUAGES = /^(ca|de|en-US|es|es-419|eu|fr|gl|hi|it|ja|ko|pt-BR|ru|uk|zh-CN)([._].*)?\.pak$/;

function needed(file) {
  if (file.endsWith('.pdb')) return false;
  const [top, second, name] = file.split('/');
  if (top === 'bin') return !NOT_NEEDED.test(file);
  if (top === 'data') return second === 'libobs' || (second === 'obs-plugins' && MODULES.includes(name));
  if (top !== 'obs-plugins') return false;
  if (name === 'locales') return LANGUAGES.test(path.basename(file));
  // Besides the plugins: Chromium's files, for the browser sources, and the libraries of the delay.
  return MODULES.includes(name.replace(/\.dll$/, '')) || /^(obs-browser-page\.exe|(libcef|chrome_elf|libEGL|libGLESv2|av\w+-\d+|swresample-\d+)\.dll|.+\.(pak|dat|bin))$/.test(name);
}

function files(dir, under = '') {
  return fs.readdirSync(path.join(dir, under), { withFileTypes: true }).flatMap((f) => (f.isDirectory() ? files(dir, `${under}${f.name}/`) : [under + f.name]));
}

const root = path.join(import.meta.dirname, '..');
const to = path.resolve(process.argv[2] ?? path.join(root, 'vendor/engine'));
const stamp = path.join(to, 'made-of.txt');
const made = [...PARTS.map((p) => p.sha256), MODULES, NOT_NEEDED, LANGUAGES].join('\n');
if (fs.existsSync(stamp) && fs.readFileSync(stamp, 'utf8') === made) {
  console.log(`engine: already in ${to}`);
  process.exit(0);
}
fs.mkdirSync(path.dirname(to), { recursive: true });
// Next to where it goes: only whole does it take its place.
const work = fs.mkdtempSync(path.join(path.dirname(to), '.engine-'));
try {
  for (const { url, sha256 } of PARTS) {
    console.log(`engine: ${path.basename(url)}`);
    const zip = path.join(work, path.basename(url));
    const res = await fetch(url);
    if (!res.ok) throw new Error(`HTTP ${res.status}: ${url}`);
    const hash = createHash('sha256');
    const out = fs.createWriteStream(zip);
    for await (const piece of res.body) {
      hash.update(piece);
      if (!out.write(piece)) await new Promise((r) => out.once('drain', r));
    }
    await new Promise((r, no) => out.end((e) => (e ? no(e) : r())));
    if (hash.digest('hex') !== sha256) throw new Error(`Not the expected file: ${url}`);
    const all = path.join(work, 'all');
    fs.mkdirSync(all);
    // Windows' own tar reads .zip too; the one of Git Bash doesn't.
    if (process.platform === 'win32') execFileSync(path.join(process.env.SystemRoot, 'System32/tar.exe'), ['-xf', zip, '-C', all]);
    else execFileSync('unzip', ['-q', zip, '-d', all]);
    for (const file of files(all).filter(needed)) {
      const at = path.join(work, 'engine', file);
      fs.mkdirSync(path.dirname(at), { recursive: true });
      fs.renameSync(path.join(all, file), at);
    }
    fs.rmSync(all, { recursive: true });
    fs.rmSync(zip);
  }
  fs.writeFileSync(path.join(work, 'engine/made-of.txt'), made);
  fs.rmSync(to, { recursive: true, force: true });
  fs.renameSync(path.join(work, 'engine'), to);
} finally {
  fs.rmSync(work, { recursive: true, force: true });
}
const size = files(to).reduce((n, f) => n + fs.statSync(path.join(to, f)).size, 0);
console.log(`engine: ${files(to).length} files, ${Math.round(size / 1e6)} MB in ${to}`);
