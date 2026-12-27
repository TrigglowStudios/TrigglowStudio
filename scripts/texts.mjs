// Every text of the app as crates/core/texts/<language>.json, from the Electron app's two dictionaries:
// `node scripts/texts.mjs`. Goes away with them: the JSON files are then the source.
import fs from 'node:fs';
import vm from 'node:vm';

const take = (file) => {
  const src = fs.readFileSync(new URL(`../${file}`, import.meta.url), 'utf8');
  const from = src.indexOf('const DICT = {') + 'const DICT = '.length;
  const to = src.indexOf('\n}', from) + 2;
  return vm.runInNewContext(`(${src.slice(from, to)})`);
};
const screens = take('assets/i18n.js');
const app = take('src/messages.ts');
fs.mkdirSync(new URL('../crates/core/texts/', import.meta.url), { recursive: true });
for (const [tag, texts] of Object.entries(screens)) {
  // Two names mean one thing on a screen and another in a notification: the notification's take `app.`.
  const own = Object.entries(app[tag] ?? {}).map(([k, v]) => [k in screens.en && screens.en[k] !== app.en[k] ? `app.${k}` : k, v]);
  const all = Object.fromEntries([...Object.entries(texts), ...own].sort(([a], [b]) => (a < b ? -1 : 1)));
  fs.writeFileSync(new URL(`../crates/core/texts/${tag}.json`, import.meta.url), `${JSON.stringify(all, null, 1)}\n`);
}
