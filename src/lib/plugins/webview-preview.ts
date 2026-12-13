import { isTauri } from '$lib/api/core';
import { getPlatform } from '$lib/platform';

/**
 * Only the Linux webview has been checked to keep native IPC and WebRTC out
 * of the preview frame. The browser build has no `msn-preview:` scheme and
 * runs no third-party plugins.
 */
export function webviewPreviewsSupported(): boolean {
  return isTauri() && getPlatform() === 'linux';
}

/**
 * Where a `render.webview` preview frame loads from: a document the app
 * serves under its own CSP (`src-tauri/src/plugins/webview_preview.rs`).
 */
export function webviewPreviewUrl(options: {
  bg: string;
  fg: string;
  allowEval: boolean;
}): string {
  const query = new URLSearchParams({ bg: options.bg, fg: options.fg });
  if (options.allowEval) query.set('eval', '1');
  return `msn-preview://localhost/webview?${query}`;
}
