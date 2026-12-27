// The app draws its settings itself, over this frame, and says through the panel how tall they are.
if (parent !== window) {
  addEventListener('message', (e) => {
    if (e.source === parent && e.data?.type === 'trigglow:app-height') parent.postMessage({ type: 'trigglow:panel-height', height: e.data.height }, '*');
  });
}
