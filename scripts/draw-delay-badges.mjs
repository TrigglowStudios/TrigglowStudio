// Draws Dynamic Delay's badge for 1 to 60 seconds, one under another, as the plugin draws it (assets/delay-badge).
// The engine cuts them out of crates/engine/assets/delay-badges.png. Only needed when the design changes.
import { createRequire } from 'node:module';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';

const { chromium } = createRequire(import.meta.url)('playwright');
const root = path.join(import.meta.dirname, '..');
const from = path.join(root, 'assets/delay-badge');
const server = http.createServer((req, res) => {
  const file = path.join(from, path.basename(req.url));
  const type = { '.html': 'text/html', '.js': 'text/javascript', '.png': 'image/png' }[path.extname(file)] ?? 'font/ttf';
  if (!fs.existsSync(file)) return res.writeHead(404).end();
  res.writeHead(200, { 'content-type': type }).end(fs.readFileSync(file));
});
await new Promise((ready) => server.listen(0, '127.0.0.1', ready));
const browser = await chromium.launch();
const page = await browser.newPage({ bypassCSP: true });
await page.goto(`http://127.0.0.1:${server.address().port}/badge.html`);
const sheet = await page.evaluate(async () => {
  const all = document.createElement('canvas');
  [all.width, all.height] = [500, 180 * 60];
  for (let s = 1; s <= 60; s++) {
    const one = new Image();
    one.src = await window.drawBadge('Delay', `${s} s`, 'By Trigglow');
    await one.decode();
    // Only the words change: the rest is just in the first one.
    if (s === 1) all.getContext('2d').drawImage(one, 0, 0);
    else all.getContext('2d').drawImage(one, 145, 12, 345, 128, 145, 180 * (s - 1) + 12, 345, 128);
  }
  return all.toDataURL('image/png');
});
await browser.close();
server.close();
const to = path.join(root, 'crates/engine/assets/delay-badges.png');
fs.mkdirSync(path.dirname(to), { recursive: true });
fs.writeFileSync(to, Buffer.from(sheet.split(',')[1], 'base64'));
console.log(to, fs.statSync(to).size);
