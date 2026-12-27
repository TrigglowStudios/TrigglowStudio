// A pretend Trigglow on localhost:5199, to look at the Rust app without an account: one streamer, signed in with the
// session "tok" (or from the app: the second poll approves it), and a panel that frames every page of the app.
//   node scripts/pretend-trigglow.mjs
//   TRIGGLOW_WEB_URL=http://localhost:5199 TRIGGLOW_API_URL=http://localhost:5199 cargo run -p trigglow-studio
// Its sidebar opens the editor and the settings where the web has them; START=/app/studio starts there, with a menu of
// the page over the app's screen.
// It prints what the app asks for and what its pages tell the panel ("PAGE …").
import { createHash } from 'node:crypto';
import http from 'node:http';

const SITE = 'http://localhost:5199';
let polls = 0;

// The update an installed copy finds. To look at it on Linux: APPIMAGE=<any file, which gets replaced> cargo run …
const UPDATE = Buffer.from('#!/bin/sh\necho updated\n'.padEnd(5e6));
const FEED = `version: 99.0.0\nfiles:\n  - url: Trigglow-99.0.0.AppImage\n    sha512: ${createHash('sha512').update(UPDATE).digest('base64')}\n    size: ${UPDATE.length}\n`;

const PANEL = `<!doctype html><meta charset="utf-8"><body style="margin:0;padding:12px 12px 12px 92px;background:#161318;color:#efe9e1;font:14px sans-serif">
<style>[hidden]{display:none!important}iframe{border:0;width:100%;display:block;margin:4px 0}#pages{display:grid;grid-template-columns:1fr 1fr;gap:12px;align-items:start}</style>
<nav style="position:fixed;inset:0 auto 0 0;width:76px;background:#0a7a55"><button onclick="go('/app')">Panel</button><button id="studio" onclick="go('/app/studio')">Studio</button><button onclick="go('/app/settings?tab=desktop')">Ajustes</button></nav>
<div id="pages"></div><div id="room" hidden></div><div id="menu" role="menu" hidden style="position:fixed;left:60px;top:200px;width:220px;height:120px;background:#c2410c">Menu</div><script>
const O = window.__trigglowPages;
const say = (...a) => fetch('/log?' + encodeURIComponent(a.join(' ')));
say('origin', O);
const frames = ['install.html?name=Trigglow%20Alerts&lang=es&url=' + encodeURIComponent(location.origin + '/overlay/ov1'), 'settings.html?lang=es', 'clip.html?lang=es', 'text-sources.html?lang=es', 'clipstatus.html?lang=es', 'chat-tools.html'].map((page) => {
  const f = document.createElement('iframe');
  f.src = O + '/' + page; f.name = page.split('?')[0]; f.height = 0;
  pages.append(f);
  return f;
});
// The editor fills the window but for the sidebar; the settings are as high as the app says.
let framed;
const go = (path) => {
  history.pushState(null, '', path);
  const editor = path === '/app/studio', page = editor ? 'studio.html' : path.startsWith('/app/settings') ? 'settings.html' : '';
  room.hidden = !page; pages.hidden = !!page; menu.hidden = !(page && ${JSON.stringify(!!process.env.START)});
  room.replaceChildren(); framed = null;
  if (!page) return;
  framed = document.createElement('iframe');
  framed.src = O + '/' + page + '?lang=es';
  framed.style = editor ? 'position:fixed;left:92px;top:12px;width:calc(100vw - 108px);height:calc(100vh - 24px);margin:0' : 'max-width:672px';
  room.append(framed);
};
const START = ${JSON.stringify(process.env.START ?? '')};
if (START) go(START);
// Another site inside the panel: it must get nothing.
const other = document.createElement('iframe');
other.src = 'http://127.0.0.1:5199/other?' + encodeURIComponent(O);
pages.append(other);
addEventListener('message', (e) => {
  const f = [...frames, framed].find((f) => f?.contentWindow === e.source), m = e.data;
  if (!f) return;
  if (m.type === 'trigglow:panel-height') { f.height = m.height; return; }
  say('from', e.origin, f.name, JSON.stringify(m).replace(/token=\\w+/, 'token=…').slice(0, 300));
  if (m.type === 'trigglow:chat-tools-ready')
    for (const ask of [{ type: 'trigglow:obs-docks-status' }, { type: 'trigglow:chat-get-clip-toast-url' }, { type: 'trigglow:obs-dock-install', url: 'https://example.com/dock' }]) f.contentWindow.postMessage(ask, O);
});
</script>`;

const OTHER = `<!doctype html><script>
const O = decodeURIComponent(location.search.slice(1));
(async () => {
  const got = [];
  for (const path of ['/clip.html', '/ask?key=x&op=getState&arg=null']) got.push(path.slice(0, 5) + ' ' + (await fetch(O + path).then((r) => 'READ ' + r.status, () => 'blocked')));
  fetch('/log?' + encodeURIComponent('other site: ' + got.join(', ')));
})();
document.write('<iframe style="width:100%" src="' + O + '/install.html?lang=en"></iframe>');
</script>`;

http
  .createServer((req, res) => {
    const url = new URL(req.url, SITE);
    const json = (body, status = 200) => res.writeHead(status, { 'content-type': 'application/json' }).end(JSON.stringify(body));
    const html = (body) => res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' }).end(body);
    const known = /trigglow_session=tok/.test(req.headers.cookie ?? '');
    if (url.pathname === '/log') console.log('PAGE', decodeURIComponent(url.search.slice(1)));
    else console.log(req.method, url.pathname, known ? '(session)' : '');
    if (url.pathname === '/auth/plugin/start') return (polls = 0), json({ deviceCode: 'd', verificationUrl: `${SITE}/link?code=AB` });
    if (url.pathname === '/auth/plugin/poll') return json(++polls > 1 ? { status: 'approved', token: 'tok' } : { status: 'pending' });
    if (url.pathname === '/auth/me') return known ? json({ displayName: 'Ana', overlayId: 'ov1', studioAllowed: !process.env.NO_STUDIO, role: process.env.ADMIN ? 'admin' : 'streamer' }) : json({}, 401);
    if (url.pathname === '/api/profile') return known ? json({ locale: null }) : json({}, 401);
    if (url.pathname === '/api/multistream') return json({ ingestUrl: 'rtmp://localhost/live', streamKey: 'k', destinations: [{ id: '0b8f5a52-6a3f-4a07-9d8e-2f4a3c1b9e77', platform: 'kick', label: 'mine', enabled: true, connected: true }] });
    if (url.pathname === '/api/studio/accounts') return json({ accounts: [{ platform: 'youtube', label: 'My channel', ready: true }, { platform: 'twitch', label: 'me', ready: false }] });
    if (url.pathname === '/api/studio/accounts/twitch/credentials') return json({ serverUrl: 'rtmp://127.0.0.1:1935/app', streamKey: 'live_1' });
    if (url.pathname === '/api/kick/clips/limits') return json({ planId: 'plus', maxUploadSeconds: 300, freeMaxUploadSeconds: 60, plusMaxUploadSeconds: 300, maxUploadBytes: 5e8 });
    if (url.pathname === '/api/desktop/update/latest-linux.yml') return res.end(FEED);
    if (url.pathname.endsWith('.AppImage')) return res.end(UPDATE);
    if (url.pathname === '/other') return html(OTHER);
    if (url.searchParams.get('panel') === '1') return html(`<!doctype html><meta charset="utf-8"><body style="margin:0;padding:24px;background:#161318;color:#efe9e1;font:16px sans-serif">${url.pathname} ${known ? 'signed in' : 'no session'}<p><a style="color:#a18aff" href="/auth/spotify/start">link</a>`);
    if (url.pathname.startsWith('/app')) return html(PANEL);
    if (url.pathname.startsWith('/dock/')) return html(`<!doctype html><meta charset="utf-8"><body style="margin:0;padding:12px 12px 12px 92px;background:#161318;color:#efe9e1;font:14px sans-serif">${url.pathname} ${url.search.replaceAll('&', ' ')} ${known ? 'signed in' : 'no session'}<p><a style="color:#a18aff" href="/app/clips">out</a>`);
    json({}, url.pathname === '/log' ? 200 : 404);
  })
  .listen(5199);
