// What the app's own pages can ask of it when they are framed in the panel (the Rust app serves this one before their
// scripts). Every request carries this run's key, which only a page of ours can read.
(() => {
  const { key, panel } = document.currentScript.dataset;
  const around = [...location.ancestorOrigins];
  // Framed by the panel, and by nothing else: never by a page inside it.
  if (!around.length || around.some((origin) => !panel.split(' ').includes(origin))) return;
  const ask = async (op, arg = null) => {
    const res = await fetch(`/ask?${new URLSearchParams({ key, op, arg: JSON.stringify(arg) })}`);
    if (!res.ok) throw new Error(await res.text());
    return res.json();
  };
  const all = ['getState', 'obsScenes', 'obsInstall', 'setPrefs', 'clipNow', 'replayFix', 'hotkeyCapture', 'nav', 'textAdd', 'textCreate', 'textRemove',
    'obsDockInstall', 'obsDocksStatus', 'obsDocksInstall', 'obsStreamSetup', 'obsVideoFit', 'obsPrivateVoice', 'clipToastUrl', 'textUpdate'];
  window.trigglowShell = Object.fromEntries(all.map((op) => [op, (arg) => ask(op, arg)]));
})();
