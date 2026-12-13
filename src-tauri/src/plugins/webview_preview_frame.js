const parentWindow = window.parent;
let modulePromise = null;
let pendingRender = null;
let artifactUrls = new Map();
function mimeForArtifact(artifact) {
  if (artifact.kind === 'wasm') return 'application/wasm';
  if (artifact.kind === 'webScript' || /\.m?js$/i.test(artifact.fileName || ''))
    return 'text/javascript';
  return 'application/octet-stream';
}
function renderPreview(preview) {
  const root = document.getElementById('plugin-preview-root');
  if (!root) return;
  if (!preview) {
    root.textContent = '';
    return;
  }
  const mime = preview.mime || 'text/plain';
  const text = typeof preview.text === 'string' ? preview.text : '';
  if (mime === 'text/html' || mime === 'image/svg+xml') {
    root.innerHTML = text;
  } else {
    root.textContent = text;
  }
}
async function init(message) {
  for (const url of artifactUrls.values()) URL.revokeObjectURL(url);
  artifactUrls = new Map();
  const artifacts = {};
  for (const artifact of message.artifacts || []) {
    const blob = new Blob([artifact.bytes], {
      type: mimeForArtifact(artifact)
    });
    const url = URL.createObjectURL(blob);
    artifactUrls.set(artifact.id, url);
    artifacts[artifact.id] = {
      id: artifact.id,
      kind: artifact.kind,
      fileName: artifact.fileName,
      bytes: artifact.bytes,
      url
    };
  }
  const entryUrl = URL.createObjectURL(
    new Blob([message.entry], { type: 'text/javascript' })
  );
  modulePromise = import(entryUrl).then((mod) => {
    URL.revokeObjectURL(entryUrl);
    return { mod, artifacts };
  });
  try {
    await modulePromise;
  } catch (err) {
    let error = '';
    try {
      error = String(err);
    } catch {}
    parentWindow.postMessage(
      {
        type: 'mindstream-plugin-preview-failed',
        error: error || 'The preview module failed to load.'
      },
      '*'
    );
    return;
  }
  parentWindow.postMessage(
    { type: 'mindstream-plugin-preview-initialized' },
    '*'
  );
  if (pendingRender) {
    const next = pendingRender;
    pendingRender = null;
    void render(next);
  }
}
async function render(message) {
  if (!modulePromise) {
    pendingRender = message;
    return;
  }
  try {
    const { mod, artifacts } = await modulePromise;
    if (typeof mod.render !== 'function')
      throw new Error('Preview module must export render(input, ctx)');
    const result = await mod.render(message.input, {
      artifacts,
      root: document.getElementById('plugin-preview-root')
    });
    renderPreview(result && result.preview ? result.preview : result);
    parentWindow.postMessage(
      {
        type: 'mindstream-plugin-preview-result',
        token: message.token,
        diagnostics:
          result && Array.isArray(result.diagnostics) ? result.diagnostics : []
      },
      '*'
    );
  } catch (err) {
    parentWindow.postMessage(
      {
        type: 'mindstream-plugin-preview-result',
        token: message.token,
        error: err instanceof Error ? err.message : String(err)
      },
      '*'
    );
  }
}
window.addEventListener('message', (event) => {
  if (event.source !== parentWindow) return;
  const message = event.data || {};
  if (message.type === 'mindstream-plugin-preview-init') void init(message);
  if (message.type === 'mindstream-plugin-preview-render') void render(message);
});
parentWindow.postMessage({ type: 'mindstream-plugin-preview-ready' }, '*');
