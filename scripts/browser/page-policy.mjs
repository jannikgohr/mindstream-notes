import { createHash } from 'node:crypto';

/**
 * The Content-Security-Policy a web build carries in its own pages, for hosts
 * that send no header, GitHub Pages among them. Kit adds the hash of its own
 * start script to each page.
 *
 * The sync server sends the same policy as a header, and a page has to satisfy
 * both, so change `content_security_policy` in backend/server/src/web.rs too.
 * `frame-ancestors` is the exception: browsers ignore it in a page.
 * @param {string} html src/app.html, whose inline scripts are allowed by hash
 * @returns {import('@sveltejs/kit').KitConfig['csp']}
 */
export function pagePolicy(html) {
  // Browsers hash a script after turning CRLF into LF.
  const scripts = html
    .replaceAll('\r\n', '\n')
    .matchAll(/<script>([\s\S]*?)<\/script>/g);
  /** @type {`sha256-${string}`[]} */
  const hashes = Array.from(
    scripts,
    ([, body]) =>
      /** @type {const} */ (
        `sha256-${createHash('sha256').update(body).digest('base64')}`
      )
  );
  return {
    mode: 'hash',
    directives: {
      'default-src': ['self'],
      'script-src': ['self', 'wasm-unsafe-eval', ...hashes],
      'style-src': ['self', 'unsafe-inline'],
      'img-src': ['self', 'data:', 'blob:', 'https:'],
      'font-src': ['self', 'data:'],
      'media-src': ['self', 'data:', 'blob:'],
      'worker-src': ['self', 'blob:'],
      'connect-src': [
        'self',
        'data:',
        'blob:',
        'http:',
        'https:',
        'ws:',
        'wss:'
      ],
      'frame-src': ['self', 'https:'],
      'object-src': ['none'],
      'base-uri': ['self'],
      'form-action': ['none']
    }
  };
}
