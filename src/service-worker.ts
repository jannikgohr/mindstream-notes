/// <reference types="@sveltejs/kit" />
/// <reference no-default-lib="true"/>
/// <reference lib="esnext" />
/// <reference lib="webworker" />

/*
 * Offline loading and updates for the browser app. The policy and its reasons
 * are in docs/internal/browser-support.md#offline-loading-and-updates.
 */
import { base, build, files, prerendered, version } from '$service-worker';

const sw = self as unknown as ServiceWorkerGlobalScope;

const PREFIX = 'mindstream-app:';
const CURRENT = PREFIX + version;
const META = 'mindstream-app-meta';
const ACTIVATED = 'activated-versions';
// The version a tab started from stays cached until a second newer one
// activates, so a tab left open across a deploy keeps loading its own chunks.
const KEEP_VERSIONS = 2;
const IMMUTABLE = `${base}/_app/immutable/`;
// Excalidraw's fonts are 14 MB, mostly CJK subsets few drawings need, and
// not in Kit's file list. They are cached when first used. Their names carry
// a hash like the chunks, so they are kept across versions.
const FONTS = 'mindstream-app-fonts';
const FONT_DIR = `${base}/excalidraw/fonts/`;

const pages = new Set(prerendered);
const assets = new Set([...build, ...files]);
// Every browser that runs the app takes WOFF2, so KaTeX's older formats stay
// on the server.
const precached = [...assets].filter((url) => !/\.(ttf|woff)$/.test(url));

function pageKey(path: string): string | undefined {
  if (pages.has(path)) return path;
  if (path === base || path === `${base}/index.html`) return `${base}/`;
  return undefined;
}

async function cachedElsewhere(url: string): Promise<Response | undefined> {
  for (const key of await caches.keys()) {
    if (!key.startsWith(PREFIX) || key === CURRENT) continue;
    const found = await (await caches.open(key)).match(url);
    if (found) return found;
  }
  return undefined;
}

async function download(url: string): Promise<Response> {
  // Hashed files never change, so an older cache or the HTTP cache may answer.
  // Everything else is revalidated: GitHub Pages lets browsers keep it for
  // ten minutes, which would mix the old storage Wasm into the new version.
  const immutable = url.startsWith(IMMUTABLE);
  if (immutable) {
    const reused = await cachedElsewhere(url);
    if (reused) return reused;
  }
  const response = await fetch(url, {
    cache: immutable ? 'default' : 'no-cache'
  });
  if (!response.ok) throw new Error(`${url} answered ${response.status}`);
  // A redirected response can't answer a navigation.
  return response.redirected
    ? new Response(await response.blob(), {
        status: response.status,
        statusText: response.statusText,
        headers: response.headers
      })
    : response;
}

sw.addEventListener('install', (event) => {
  event.waitUntil(
    (async () => {
      const cache = await caches.open(CURRENT);
      try {
        const workers: string[] = await (
          await download(`${base}/_app/immutable/workers/files.${version}.json`)
        ).json();
        await Promise.all(
          [
            ...precached,
            ...workers.map((file) => `${base}/${file}`),
            ...pages
          ].map(async (url) => cache.put(url, await download(url)))
        );
      } catch (error) {
        // A deploy still uploading, or the network dropping. The browser
        // tries again on its next update check.
        await caches.delete(CURRENT);
        throw error;
      }
      await sw.skipWaiting();
    })()
  );
});

sw.addEventListener('activate', (event) => {
  event.waitUntil(
    (async () => {
      const meta = await caches.open(META);
      const before: string[] =
        (await (await meta.match(ACTIVATED))?.json().catch(() => [])) ?? [];
      const keep = [...before.filter((v) => v !== version), version].slice(
        -KEEP_VERSIONS
      );
      await meta.put(ACTIVATED, new Response(JSON.stringify(keep)));
      for (const key of await caches.keys())
        if (key.startsWith(PREFIX) && !keep.includes(key.slice(PREFIX.length)))
          await caches.delete(key);
      await sw.clients.claim();
    })()
  );
});

async function font(request: Request, key: string): Promise<Response> {
  const fonts = await caches.open(FONTS);
  const cached = await fonts.match(key);
  if (cached) return cached;
  const response = await fetch(request);
  if (response.ok) await fonts.put(key, response.clone());
  return response;
}

async function respond(
  request: Request,
  key: string,
  owner: string | null
): Promise<Response> {
  // The storage worker asks for the Wasm of the build it belongs to, which
  // keeps an older tab's worker off a newer engine.
  if (owner && (await caches.has(PREFIX + owner))) {
    const own = await (await caches.open(PREFIX + owner)).match(key);
    if (own) return own;
  }
  const current = await (await caches.open(CURRENT)).match(key);
  if (current) return current;
  if (key.startsWith(IMMUTABLE)) {
    const older = await cachedElsewhere(key);
    if (older) return older;
  }
  return fetch(request);
}

sw.addEventListener('fetch', (event) => {
  const { request } = event;
  if (request.method !== 'GET') return;
  const url = new URL(request.url);
  if (url.origin !== sw.location.origin) return;
  // Only the app's own pages and files. The server's API, its other pages and
  // anything not in a build go to the network untouched.
  const page = request.mode === 'navigate' ? pageKey(url.pathname) : undefined;
  if (url.pathname.startsWith(FONT_DIR)) {
    event.respondWith(font(request, url.pathname));
    return;
  }
  if (!page && !assets.has(url.pathname) && !url.pathname.startsWith(IMMUTABLE))
    return;
  event.respondWith(
    respond(request, page ?? url.pathname, url.searchParams.get('v'))
  );
});

sw.addEventListener('message', (event) => {
  if (event.data?.type === 'version') event.ports[0]?.postMessage({ version });
});
