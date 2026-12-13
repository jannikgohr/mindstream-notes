const frame = document.getElementById('plugin-preview-frame');
window.addEventListener('message', (event) => {
  if (event.source === window.parent)
    frame.contentWindow.postMessage(event.data, '*');
  else if (event.source === frame.contentWindow)
    window.parent.postMessage(event.data, '*');
});
