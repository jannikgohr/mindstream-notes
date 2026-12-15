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
const STORAGE_DIR = `${base}/browser-wasm/`;
// Excalidraw's fonts are 14 MB, mostly CJK subsets few drawings need, and
// not in Kit's file list. They are cached when first used. Their names carry
// a hash like the chunks, so they are kept across versions.
const FONTS = 'mindstream-app-fonts';
const FONT_DIR = `${base}/excalidraw/fonts/`;
// The Typst compiler is about 37 MB and only Typst documents need it, so it
// too is cached when first used. Its directory is named after its contents,
// so a build with a different compiler replaces the cached one.
const TYPST = 'mindstream-app-typst';
const TYPST_DIR = `${base}/typst/`;

const pages = new Set(prerendered);
const assets = new Set([...build, ...files]);
// Every browser that runs the app takes WOFF2, so KaTeX's older formats stay
// on the server. The lazy sync and importer Wasm modules are cached on first
// use rather than during initial install so first-visit startup stays small.
const LAZY_WASM =
  /(?:^|\/)browser-wasm\/(?:import|storage-sync)(?:_bg\.wasm|\.js)$/;
const precached = [...assets].filter(
  (url) => !/\.(ttf|woff)$/.test(url) && !LAZY_WASM.test(url)
);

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

async function sha256(body: ArrayBuffer): Promise<string> {
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', body));
  return Array.from(digest, (byte) => byte.toString(16).padStart(2, '0')).join(
    ''
  );
}

/** Throws when a deploy that started after this install answers instead. */
async function checkBuild(
  url: string,
  response: Response,
  digests: Record<string, string>
): Promise<void> {
  const expected = digests[url.slice(base.length + 1)];
  if (
    expected &&
    (await sha256(await response.clone().arrayBuffer())) !== expected
  )
    throw new Error(`${url} belongs to another build`);
  if (!pages.has(url)) return;
  const html = await response.clone().text();
  for (const [file] of html.matchAll(/\/_app\/immutable\/[^"'\s)]+/g))
    if (!assets.has(base + file))
      throw new Error(`${url} belongs to another build`);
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
  // The storage worker of the page that installs this has already fetched the
  // engine under its build's URL, so asking for that one revalidates it in the
  // HTTP cache instead of downloading it again.
  const response = await fetch(
    url.startsWith(STORAGE_DIR) ? `${url}?v=${version}` : url,
    { cache: immutable ? 'default' : 'no-cache' }
  );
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
        const manifestUrl = `${base}/_app/immutable/precache.${version}.json`;
        const manifestResponse = await download(manifestUrl);
        const list: { workers: string[]; digests: Record<string, string> } =
          await manifestResponse.clone().json();
        await cache.put(manifestUrl, manifestResponse);
        await Promise.all(
          [
            ...precached,
            ...list.workers.map((file) => `${base}/${file}`),
            ...pages
          ].map(async (url) => {
            const response = await download(url);
            await checkBuild(url, response, list.digests);
            await cache.put(url, response);
          })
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

async function typst(event: FetchEvent, path: string): Promise<Response> {
  const cache = await caches.open(TYPST);
  const cached = await cache.match(path);
  if (cached) return cached;
  const response = await fetch(event.request);
  if (response.ok) {
    const copy = response.clone();
    const directory = path.slice(0, path.lastIndexOf('/') + 1);
    event.waitUntil(
      (async () => {
        await cache.put(path, copy);
        for (const key of await cache.keys())
          if (!new URL(key.url).pathname.startsWith(directory))
            await cache.delete(key);
      })()
    );
  }
  return response;
}

async function readBuildDigests(
  targetVersion: string
): Promise<Record<string, string> | undefined> {
  const manifestUrl = `${base}/_app/immutable/precache.${targetVersion}.json`;
  const cacheName = PREFIX + targetVersion;
  if (await caches.has(cacheName)) {
    const cached = await (await caches.open(cacheName)).match(manifestUrl);
    if (cached) {
      const parsed = (await cached.json().catch(() => null)) as {
        digests?: Record<string, string>;
      } | null;
      if (parsed?.digests) return parsed.digests;
    }
  }
  const response = await fetch(manifestUrl, { cache: 'default' }).catch(
    () => undefined
  );
  if (!response?.ok) return undefined;
  const parsed = (await response.json().catch(() => null)) as {
    digests?: Record<string, string>;
  } | null;
  return parsed?.digests;
}

async function respondLazyWasm(
  request: Request,
  key: string,
  owner: string | null
): Promise<Response> {
  const targetVersion = owner ?? version;
  const cacheName = PREFIX + targetVersion;
  const hasCache = await caches.has(cacheName);
  if (hasCache) {
    const cached = await (await caches.open(cacheName)).match(key);
    if (cached) return cached;
  }
  // Never fall back to another build's cache or serve an unverified network
  // copy: JS glue and Wasm must match the requesting build's precache digests.
  const digests = await readBuildDigests(targetVersion);
  const expected = digests?.[key.slice(base.length + 1)];
  if (!expected) {
    return new Response('Build manifest unavailable for lazy Wasm asset', {
      status: 503
    });
  }
  const response = await fetch(request, { cache: 'no-cache' });
  if (!response.ok) return response;
  const actual = await sha256(await response.clone().arrayBuffer());
  if (actual !== expected) {
    return new Response(`${key} belongs to another build`, { status: 409 });
  }
  if (hasCache || targetVersion === version) {
    const cache = await caches.open(cacheName);
    await cache.put(key, response.clone());
  }
  return response;
}

async function respond(
  request: Request,
  key: string,
  owner: string | null
): Promise<Response> {
  if (LAZY_WASM.test(key)) {
    return respondLazyWasm(request, key, owner);
  }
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
  if (url.pathname.startsWith(TYPST_DIR)) {
    event.respondWith(typst(event, url.pathname));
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
