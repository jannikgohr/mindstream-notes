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
 * hashed files as immutable, everything else `no-cache`, and `index.html`
 * for extensionless paths. A test swaps the directory to deploy another
 * build, and stops the server to go offline.
 */
export async function serveBuild(
  root: string,
  base = '',
  port = 0
): Promise<{
  url: string;
  deploy(next: string): void;
  stop(): Promise<void>;
}> {
  let dir = root;
  const server: Server = createServer(async (request, response) => {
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
      const body = await readFile(file);
      response.writeHead(200, {
        'Content-Type': TYPES[extname(file)] ?? 'application/octet-stream',
        'Cache-Control': relative.startsWith('_app/immutable/')
          ? 'public, max-age=31536000, immutable'
          : 'no-cache'
      });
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
