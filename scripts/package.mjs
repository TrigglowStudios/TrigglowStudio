// The installers of the Rust version, for the system this runs on, in release/.
// Usage: node scripts/package.mjs [--dir]     (--dir: only the folder with everything, release/app)
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const root = path.join(import.meta.dirname, '..');
const windows = process.platform === 'win32';
const run = (command, args) => execFileSync(command, args, { cwd: root, stdio: 'inherit' });
const at = (...p) => path.join(root, ...p);
const app = at('release/app');

run('cargo', ['build', '--release', '--locked', '-p', 'trigglow-studio']);
if (windows) run(process.execPath, ['scripts/fetch-engine.mjs']);

fs.rmSync(app, { recursive: true, force: true });
fs.mkdirSync(app, { recursive: true });
const put = (from, to) => fs.cpSync(from, path.join(app, to), { recursive: true });
const built = path.join(process.env.CARGO_TARGET_DIR ?? at('target'), 'release', windows ? 'trigglow-studio.exe' : 'trigglow-studio');
put(built, windows ? 'Trigglow.exe' : 'trigglow-studio');
if (!windows) put(at('packaging/trigglow.sh'), 'trigglow');
put(at('assets'), 'assets');
fs.rmSync(path.join(app, 'assets/delay-badge'), { recursive: true });
put(at('licenses'), 'licenses');
put(at('LICENSE'), 'licenses/LICENSE.txt');
if (windows) {
  put(at('vendor/engine'), 'engine');
  // The engine looks for its helpers next to the program.
  for (const helper of ['obs-ffmpeg-mux', 'obs-nvenc-test', 'obs-amf-test', 'obs-qsv-test']) {
    fs.renameSync(path.join(app, `engine/bin/64bit/${helper}.exe`), path.join(app, `${helper}.exe`));
  }
}
const ffmpeg = windows ? 'ffmpeg.exe' : 'ffmpeg';
put(at('node_modules/ffmpeg-static', ffmpeg), ffmpeg);
put(at('node_modules/ffmpeg-static', `${ffmpeg}.LICENSE`), 'licenses/ffmpeg.LICENSE.txt');
fs.mkdirSync(path.join(app, 'resources')); // where the packages leave which one they are

if (!process.argv.includes('--dir')) {
  const version = /^version = "(.+)"/m.exec(fs.readFileSync(at('Cargo.toml'), 'utf8'))[1];
  const builder = path.join(root, 'node_modules/electron-builder/cli.js');
  run(process.execPath, [builder, '--prepackaged', app, '--config', 'packaging/builder.yml', `-c.extraMetadata.version=${version}`, '--publish', 'never']);
}
