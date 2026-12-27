// Writes crates/core/src/money.json: how each of the app's languages writes money, taken from Node's Intl.
// Usage: node scripts/money-table.mjs
import fs from 'node:fs';

const LOCALES = ['en', 'es', 'pt-BR', 'zh', 'fr', 'it', 'de', 'ru', 'ko', 'ja', 'hi', 'ca', 'uk', 'ca-valencia', 'eu', 'gl'];
const currencies = Intl.supportedValuesOf('currency');
const fmt = (locale, currency) => new Intl.NumberFormat(locale, { style: 'currency', currency });
const part = (parts, type) => parts.find((p) => p.type === type)?.value ?? '';

const digits = {};
for (const c of currencies) {
  const n = fmt('en', c).resolvedOptions().maximumFractionDigits;
  if (n !== 2) digits[c] = n;
}
const locales = {};
for (const l of LOCALES) {
  const big = fmt(l, 'EUR').formatToParts(1234567.5);
  const symbols = {};
  for (const c of currencies) {
    const s = part(fmt(l, c).formatToParts(1), 'currency');
    if (s !== c) symbols[c] = s;
  }
  const layout = (n, c) => fmt(l, c).formatToParts(n).map((p) => (p.type === 'currency' ? '¤' : ['integer', 'group', 'decimal', 'fraction'].includes(p.type) ? '#' : p.value)).join('').replace(/#+/, '#');
  locales[l] = {
    group: part(big, 'group'),
    decimal: part(big, 'decimal'),
    minGroup: fmt(l, 'EUR').formatToParts(1234).some((p) => p.type === 'group') ? 4 : 5,
    indian: part(big, 'integer') === '12',
    // A symbol made of letters ("CHF") gets a space in some languages where "€" doesn't.
    positive: [layout(1, 'EUR'), layout(1, 'CHF')],
    negative: [layout(-1, 'EUR'), layout(-1, 'CHF')],
    symbols,
  };
}
fs.writeFileSync(new URL('../crates/core/src/money.json', import.meta.url), JSON.stringify({ digits, locales }) + '\n');

// Samples for the test, straight from Intl.
const samples = [];
for (const l of LOCALES) for (const c of ['EUR', 'USD', 'JPY', 'CHF', 'MXN', 'INR', 'KWD', 'BRL']) for (const n of [0, 5, 1234.5, 12345.67, 1234567.89, -3.2]) samples.push([l, c, n, fmt(l, c).format(n)]);
fs.writeFileSync(new URL('../crates/core/src/money.samples.json', import.meta.url), '[\n' + samples.map((s) => JSON.stringify(s)).join(',\n') + '\n]\n');
