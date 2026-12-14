import { createServer, type Server } from 'node:http';
import { readFile, stat } from 'node:fs/promises';
import { extname, join, normalize } from 'node:path';

const TYPES: Record<string, string> = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript',
  '.mjs': 'text/javascript',
  '.css': 'text/css',
  '.json': 'application/json',
  '.wasm': 'application/wasm',
  '.webmanifest': 'application/manifest+json',
  '.png': 'image/png',
  '.ico': 'image/x-icon',
  '.svg': 'image/svg+xml',
  '.woff2': 'font/woff2',
  '.woff': 'font/woff',
  '.ttf': 'font/ttf'
};

/**
 * Serves a build the way the sync server does (backend/server/src/web.rs):
 * hashed files as immutable, everything else `no-cache`, `index.html` for
 * extensionless paths, and a 304 for a file whose date the request already
 * has, as tower-http's `ServeDir` answers. A test swaps the directory to
 * deploy another build, and stops the server to go offline. `requests` lists
 * what was asked for, in order.
 */
export async function serveBuild(
  root: string,
  base = '',
  port = 0
): Promise<{
  url: string;
  requests: { url: string; conditional: boolean }[];
  deploy(next: string): void;
  stop(): Promise<void>;
}> {
  let dir = root;
  const requests: { url: string; conditional: boolean }[] = [];
  const server: Server = createServer(async (request, response) => {
    const since = request.headers['if-modified-since'];
    requests.push({
      url: request.url ?? '/',
      conditional: since !== undefined
    });
    const path = decodeURIComponent(
      new URL(request.url ?? '/', 'http://x').pathname
    );
    if (base && path === base) {
      response.writeHead(301, { Location: `${base}/` }).end();
      return;
    }
    if (!path.startsWith(`${base}/`)) {
      response.writeHead(404).end();
      return;
    }
    const relative = normalize(path.slice(base.length)).replace(/^\/+/, '');
    if (relative.startsWith('..')) {
      response.writeHead(404).end();
      return;
    }
    let file = join(dir, relative);
    try {
      if ((await stat(file)).isDirectory()) file = join(file, 'index.html');
    } catch {
      if (extname(relative) || relative.startsWith('_app/immutable/')) {
        response.writeHead(404).end();
        return;
      }
      file = join(dir, 'index.html');
    }
    try {
      const modified = (await stat(file)).mtime;
      const headers = {
        'Content-Type': TYPES[extname(file)] ?? 'application/octet-stream',
        'Cache-Control': relative.startsWith('_app/immutable/')
          ? 'public, max-age=31536000, immutable'
          : 'no-cache',
        'Last-Modified': modified.toUTCString()
      };
      // ServeDir answers 304 up to the date asked about. A test deploys by
      // switching to files copied at another time, older ones included, so
      // only the same date counts as unchanged here.
      if (since === headers['Last-Modified']) {
        response.writeHead(304, headers).end();
        return;
      }
      const body = await readFile(file);
      response.writeHead(200, headers);
      response.end(body);
    } catch {
      response.writeHead(404).end();
    }
  });
  await new Promise<void>((resolve, reject) => {
    server.once('error', reject);
    server.listen(port, '127.0.0.1', resolve);
  });
  const { port: bound } = server.address() as { port: number };
  return {
    url: `http://localhost:${bound}${base}/`,
    requests,
    deploy(next) {
      dir = next;
    },
    stop: () =>
      new Promise((resolve) => {
        server.closeAllConnections();
        server.close(() => resolve());
      })
  };
}
