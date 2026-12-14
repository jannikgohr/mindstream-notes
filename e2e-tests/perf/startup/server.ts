import { createServer } from 'node:http';
import { createSecureServer } from 'node:http2';
import { spawnSync } from 'node:child_process';
import {
  cpSync,
  createReadStream,
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync
} from 'node:fs';
import { brotliCompress, constants } from 'node:zlib';
import { promisify } from 'node:util';
import { extname, join, normalize } from 'node:path';
import { Transform } from 'node:stream';

const TYPES: Record<string, string> = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript',
  '.mjs': 'text/javascript',
  '.css': 'text/css',
  '.json': 'application/json',
  '.wasm': 'application/wasm',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.ico': 'image/x-icon',
  '.woff2': 'font/woff2',
  '.woff': 'font/woff',
  '.ttf': 'font/ttf',
  '.txt': 'text/plain; charset=utf-8',
  '.webmanifest': 'application/manifest+json'
};
const COMPRESSED = /\.(html|js|mjs|css|json|svg|wasm|txt|webmanifest)$/;

function files(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) =>
    entry.isDirectory() ? files(join(dir, entry.name)) : [join(dir, entry.name)]
  );
}

/**
 * A copy of `build` with a brotli copy beside each text file over 1 KiB, as
 * the server image's web stage writes them (quality 11). Kept per build id
 * under `cache`, since compressing the whole app takes a minute or two.
 */
export async function precompressed(
  build: string,
  cache: string
): Promise<string> {
  const id = JSON.parse(
    readFileSync(join(build, '_app/version.json'), 'utf8')
  ).version;
  const dir = join(cache, `web-${id}`);
  if (existsSync(join(dir, '.complete'))) return dir;
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(cache, { recursive: true });
  cpSync(build, dir, { recursive: true });
  const compress = promisify(brotliCompress);
  const queue = files(dir).filter(
    (file) => COMPRESSED.test(file) && statSync(file).size > 1024
  );
  await Promise.all(
    Array.from({ length: 4 }, async () => {
      for (let file = queue.pop(); file; file = queue.pop())
        writeFileSync(
          `${file}.br`,
          await compress(readFileSync(file), {
            params: { [constants.BROTLI_PARAM_QUALITY]: 11 }
          })
        );
    })
  );
  writeFileSync(join(dir, '.complete'), '');
  return dir;
}

export interface Link {
  /** Added before each response starts, like a round trip. */
  latencyMs: number;
  /** Shared by every response body; 0 is unlimited. */
  kbps: number;
}

/** A self-signed certificate for 127.0.0.1, made with `openssl`. */
function certificate(dir: string): { key: Buffer; cert: Buffer } {
  const key = join(dir, 'key.pem');
  const cert = join(dir, 'cert.pem');
  if (!existsSync(cert)) {
    mkdirSync(dir, { recursive: true });
    const made = spawnSync(
      'openssl',
      [
        'req',
        '-x509',
        '-newkey',
        'rsa:2048',
        '-nodes',
        '-days',
        '3650',
        '-subj',
        '/CN=127.0.0.1',
        '-addext',
        'subjectAltName=IP:127.0.0.1',
        '-keyout',
        key,
        '-out',
        cert
      ],
      { stdio: 'ignore' }
    );
    if (made.status !== 0) throw new Error('--h2 needs openssl on the PATH');
  }
  return { key: readFileSync(key), cert: readFileSync(cert) };
}

/** The SHA-256 of the certificate's public key, for Chromium's
 * `--ignore-certificate-errors-spki-list`. */
export function spkiHash(dir: string): string {
  const pub = spawnSync(
    'openssl',
    ['x509', '-in', join(dir, 'cert.pem'), '-pubkey', '-noout'],
    { encoding: 'utf8' }
  ).stdout;
  const der = spawnSync('openssl', ['pkey', '-pubin', '-outform', 'der'], {
    input: pub
  }).stdout;
  return spawnSync('openssl', ['dgst', '-sha256', '-binary'], { input: der })
    .stdout.toString('base64')
    .trim();
}

/**
 * Serves a build the way backend/server/src/web.rs does: the brotli copy when
 * the browser takes it, hashed files as immutable, everything else
 * `no-cache`, `index.html` for extensionless paths, and a 304 for a file not
 * modified since the date the request has, as tower-http's `ServeDir`
 * answers. `link` slows it down to a network's speed. With `h2` it speaks
 * HTTP/2 over TLS, as a site behind a reverse proxy does.
 */
export async function serve(
  dir: string,
  link: Link,
  h2?: { certDir: string }
): Promise<{ url: string; sent(): number; stop(): Promise<void> }> {
  let sent = 0;
  let free = 0;
  const rate = link.kbps * 1024;
  const shaped = () =>
    new Transform({
      transform(chunk: Buffer, _, done) {
        sent += chunk.length;
        if (!rate) return done(null, chunk);
        const now = performance.now();
        free = Math.max(free, now) + (chunk.length / rate) * 1000;
        setTimeout(() => done(null, chunk), free - now);
      }
    });
  const handler = async (
    request: import('node:http').IncomingMessage,
    response: import('node:http').ServerResponse
  ) => {
    if (link.latencyMs)
      await new Promise((resolve) => setTimeout(resolve, link.latencyMs));
    const path = decodeURIComponent(
      new URL(request.url ?? '/', 'http://x').pathname
    );
    let file = join(dir, normalize(path));
    if (!file.startsWith(dir)) return void response.writeHead(404).end();
    if (existsSync(file) && statSync(file).isDirectory())
      file = join(file, 'index.html');
    if (!existsSync(file)) {
      if (extname(path) || path.startsWith('/_app/immutable/'))
        return void response.writeHead(404).end();
      file = join(dir, 'index.html');
    }
    const headers: Record<string, string> = {
      'content-type': TYPES[extname(file)] ?? 'application/octet-stream',
      'cache-control': path.startsWith('/_app/immutable/')
        ? 'public, max-age=31536000, immutable'
        : 'no-cache',
      vary: 'accept-encoding'
    };
    if (
      /\bbr\b/.test(String(request.headers['accept-encoding'] ?? '')) &&
      existsSync(`${file}.br`)
    ) {
      headers['content-encoding'] = 'br';
      file = `${file}.br`;
    }
    const modified = statSync(file).mtime;
    headers['last-modified'] = modified.toUTCString();
    const since = request.headers['if-modified-since'];
    if (
      since &&
      Math.floor(modified.getTime() / 1000) * 1000 <= Date.parse(since)
    )
      return void response.writeHead(304, headers).end();
    headers['content-length'] = String(statSync(file).size);
    response.writeHead(200, headers);
    createReadStream(file, { highWaterMark: 16 * 1024 })
      .pipe(shaped())
      .pipe(response);
  };
  const server = h2
    ? createSecureServer(
        { allowHTTP1: true, ...certificate(h2.certDir) },
        handler as never
      )
    : createServer(handler);
  const sessions = new Set<import('node:http2').Http2Session>();
  server.on('session', (session: import('node:http2').Http2Session) => {
    sessions.add(session);
    session.once('close', () => sessions.delete(session));
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { port } = server.address() as { port: number };
  return {
    url: `${h2 ? 'https' : 'http'}://127.0.0.1:${port}/`,
    sent: () => sent,
    stop: () =>
      new Promise((resolve) => {
        if ('closeAllConnections' in server) server.closeAllConnections();
        for (const session of sessions) session.destroy();
        server.close(() => resolve());
      })
  };
}
