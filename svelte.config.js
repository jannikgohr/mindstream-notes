import adapter from '@sveltejs/adapter-static';
import { vitePreprocess } from '@sveltejs/vite-plugin-svelte';
import { readFileSync } from 'node:fs';
import { pagePolicy } from './scripts/browser/page-policy.mjs';

// One id per build for the pages, the service worker and the storage worker,
// which asks for the Wasm of its own build. Kit and Vite each load this file,
// so the first load picks the id and the environment carries it to the rest.
process.env.VITE_APP_BUILD ??= Date.now().toString();

// The Pages demo ships no service worker and no manifest: see
// docs/internal/browser-support.md#github-pages-demo.
const demo = process.env.VITE_BROWSER_DEMO === '1';

// scripts/browser/run.mjs sets it for web builds only. The app's web view has a
// policy of its own in tauri.conf.json, with schemes this one would block.
const webPolicy = process.env.MINDSTREAM_WEB_CSP === '1';

/**
 * SvelteKit configured as a single-page app (SPA) for Tauri.
 * adapter-static with a fallback page makes the whole app client-rendered;
 * SSR is disabled so dockview / Milkdown / Tauri APIs (browser-only) just work.
 *
 * @type {import('@sveltejs/kit').Config}
 */
const config = {
  preprocess: vitePreprocess(),
  kit: {
    paths: { base: process.env.BROWSER_BASE_PATH ?? '', relative: false },
    version: { name: process.env.VITE_APP_BUILD },
    // Kit bundles no service worker when this file does not exist.
    files: demo ? { serviceWorker: 'src/no-service-worker' } : {},
    csp: webPolicy
      ? pagePolicy(
          readFileSync(new URL('src/app.html', import.meta.url), 'utf8')
        )
      : undefined,
    // src/lib/browser/app-update.ts registers it, only in a browser build.
    serviceWorker: {
      register: false,
      files: (file) => !file.endsWith('.d.ts') && file !== '.nojekyll'
    },
    adapter: adapter({
      pages: '.output/build',
      assets: '.output/build',
      fallback: 'index.html',
      precompress: false,
      strict: true
    }),
    outDir: '.output/svelte-kit',
    alias: {
      $lib: 'src/lib',
      '$lib/*': 'src/lib/*',
      '@mindstream/svelte-kanban': 'packages/svelte-kanban/src/index.ts'
    },
    typescript: {
      /*
       * Pull our .tsx files (the React/Excalidraw island under
       * src/lib/freeform/) into SvelteKit's generated
       * .output/svelte-kit/tsconfig.json. The default include globs
       * only `*.js`, `*.ts`, and `*.svelte`, so without this hook
       * editors (WebStorm, VS Code) report
       *   "File is not included in any tsconfig.json"
       * and the `$lib` path alias fails to resolve inside the .tsx —
       * svelte-check still passes because it walks files directly,
       * but the IDE relies strictly on `include`.
       *
       * Mutating the passed-in config is the supported way to
       * augment SvelteKit's generated tsconfig — the change survives
       * regeneration. Mirror existing patterns so we don't drop
       * .svelte / .ts coverage.
       */
      config: (cfg) => {
        const tsxGlob = '../../src/**/*.tsx';
        if (Array.isArray(cfg.include) && !cfg.include.includes(tsxGlob)) {
          cfg.include.push(tsxGlob);
        }
        return cfg;
      }
    }
  }
};

export default config;
