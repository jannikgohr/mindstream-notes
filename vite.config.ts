import { sveltekit } from '@sveltejs/kit/vite';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig, type Plugin } from 'vite';
import { fileURLToPath } from 'node:url';
import { realpathSync } from 'node:fs';
import { excalidrawFonts } from './src-tauri/scripts/excalidraw-fonts.mjs';
import { pluginComponents } from './scripts/browser/plugin-components.mjs';
import { precacheFiles } from './scripts/browser/precache-files.mjs';
import { typstCompiler } from './scripts/browser/typst-compiler.mjs';
import { bundledPackages } from './scripts/notices/bundled-packages.mjs';

function isIgnorableWarning(message: string, filePath = ''): boolean {
  return (
    (message.includes('listenerCtx') &&
      message.includes('UNUSED_EXTERNAL_IMPORT')) ||
    message.includes('@svar-ui/lib-dom') ||
    message.includes('@svar-ui/lib-state') ||
    (filePath.includes('node_modules/file-type') &&
      message.includes('Use of eval')) ||
    (message.includes('node_modules/file-type') &&
      message.includes('Use of eval'))
  );
}

/**
 * Drop warnings we've decided are noise. We can't use
 * `build.rollupOptions.onwarn` here because @sveltejs/kit overwrites it
 * with its own handler — but plugin-level `onLog` runs before that and
 * Rollup respects a falsy return as "suppress this log entirely".
 *
 *   INVALID_ANNOTATION in node_modules: bits-ui's nested `runed` ships
 *   `/* #__PURE__ *\/` annotations Rollup can't parse from those
 *   positions; not our bug, can't fix at the source.
 *
 *   UNUSED_EXTERNAL_IMPORT for listenerCtx: false positive — the symbol
 *   IS used at runtime inside an $effect body in EditorToolbar.svelte,
 *   but Svelte 5's compiler output hides it from Rollup's tree-shake
 *   analysis.
 *
 *   UNUSED_EXTERNAL_IMPORT / EVAL under @svar-ui and file-type: warnings from
 *   third-party bundles we consume through the Kanban editor. They are useful
 *   upstream, but not actionable in this repo and drown out local warnings in
 *   browser e2e output.
 */
function silenceUpstreamWarnings(): Plugin {
  return {
    name: 'silence-upstream-warnings',
    enforce: 'pre',
    onLog(level, log) {
      if (level !== 'warn') return;
      const filePath = log.id ?? log.loc?.file ?? '';
      const message = log.message ?? '';
      if (isIgnorableWarning(message, filePath)) {
        return false;
      }
      if (
        log.code === 'INVALID_ANNOTATION' &&
        filePath.includes('node_modules')
      ) {
        return false;
      }
      if (
        log.code === 'UNUSED_EXTERNAL_IMPORT' &&
        typeof log.message === 'string' &&
        log.message.includes('listenerCtx')
      ) {
        return false;
      }
      if (
        log.code === 'UNUSED_EXTERNAL_IMPORT' &&
        filePath.includes('node_modules') &&
        typeof log.message === 'string' &&
        (log.message.includes('@svar-ui/lib-dom') ||
          log.message.includes('@svar-ui/lib-state'))
      ) {
        return false;
      }
      if (log.code === 'EVAL' && filePath.includes('node_modules/file-type')) {
        return false;
      }
    }
  };
}

// Tauri expects a fixed port and ignores hidden Vite cache changes.
const host = process.env.TAURI_DEV_HOST;
/**
 * A sync server to stand in for the one that hosts the web app, during
 * `pnpm dev`. Its API, rooms and change feed answer on Vite's own origin, as
 * they do where the server serves the app, so the browser needs no CORS.
 */
const devServer = process.env.MINDSTREAM_DEV_SERVER;
const packageJsonPath = fileURLToPath(new URL('package.json', import.meta.url));
const workspacePackagesPath = fileURLToPath(
  new URL('packages', import.meta.url)
);
const notices = bundledPackages();
const folioPackagePath = realpathSync(
  fileURLToPath(new URL('node_modules/folio-codemirror', import.meta.url))
);

export default defineConfig({
  plugins: [
    silenceUpstreamWarnings(),
    excalidrawFonts(),
    pluginComponents(),
    process.env.VITE_BROWSER_DEMO !== '1' && precacheFiles(),
    typstCompiler(),
    tailwindcss(),
    sveltekit(),
    // React JSX transform — scoped to .tsx files so it doesn't touch
    // .ts / .svelte (which are owned by SvelteKit's pipeline). The only
    // React in the app today is the Excalidraw island under src/lib/freeform/
    // (lazy-loaded when a drawing note is opened); leaving the include
    // narrow keeps the markdown editor and the rest of the SPA on the
    // Svelte-only path.
    react({ include: /\.tsx$/ }),
    ...notices.client
  ],

  resolve: {
    // `@milkdown/plugin-diff` pins its `@milkdown/*` deps to 7.21.x, which pnpm
    // installs nested alongside the editor's 7.20.x. Two copies of @milkdown/ctx
    // / core mean two ProseMirror-plugin/context identities, so the diff plugin
    // wouldn't share the editor's context. Force a single instance of each so
    // the plugin runs against the same context the editor uses.
    dedupe: [
      '@milkdown/ctx',
      '@milkdown/core',
      '@milkdown/utils',
      '@milkdown/transformer',
      '@milkdown/prose',
      // folio-codemirror is linked from a Folio checkout with its own
      // node_modules. CodeMirror breaks with two copies of its state module.
      '@codemirror/state',
      '@codemirror/view',
      '@codemirror/language',
      '@lezer/highlight'
    ]
  },

  // Pre-bundle deps Vite would otherwise discover mid-session. It doesn't
  // follow every `import()` (lazy note editors, PDF viewer, Excalidraw,
  // dockview) or the Tauri-only API modules, so it finds them as features
  // activate and reloads the page to re-optimise. On the Android WebView
  // that reload aborts in-flight dynamic imports and white-screens; listing
  // them here folds everything into the first pass. Keep in sync as new
  // heavy / `import()`ed deps are added.
  optimizeDeps: {
    include: [
      '@codemirror/commands',
      '@codemirror/lang-markdown',
      '@codemirror/language',
      '@codemirror/state',
      '@codemirror/view',
      '@excalidraw/excalidraw',
      '@floating-ui/dom',
      '@internationalized/date',
      '@jis3r/icons',
      '@lezer/highlight',
      '@lucide/svelte',
      '@milkdown/crepe',
      '@milkdown/kit/component/image-block',
      '@milkdown/kit/core',
      '@milkdown/kit/plugin/history',
      '@milkdown/kit/plugin/listener',
      '@milkdown/kit/plugin/upload',
      '@milkdown/kit/preset/commonmark',
      '@milkdown/kit/preset/gfm',
      '@milkdown/kit/prose/commands',
      '@milkdown/kit/prose/history',
      '@milkdown/kit/prose/model',
      '@milkdown/kit/prose/state',
      '@milkdown/kit/prose/transform',
      '@milkdown/kit/prose/view',
      '@milkdown/kit/utils',
      '@milkdown/plugin-collab',
      '@milkdown/plugin-diff',
      '@svar-ui/core-locales',
      '@svar-ui/kanban-locales',
      '@svar-ui/kanban-provider',
      '@svar-ui/kanban-store',
      '@svar-ui/lib-dom',
      '@svar-ui/lib-state',
      '@svar-ui/svelte-core',
      '@svar-ui/svelte-editor',
      '@svar-ui/svelte-menu',
      '@svar-ui/svelte-toolbar',
      '@tauri-apps/api/core',
      '@tauri-apps/api/event',
      '@tauri-apps/api/webviewWindow',
      '@tauri-apps/api/window',
      '@tauri-apps/plugin-autostart',
      '@tauri-apps/plugin-process',
      '@tauri-apps/plugin-shell',
      '@tauri-apps/plugin-updater',
      'bits-ui',
      'clsx',
      'dockview',
      'dockview-core',
      'image-js',
      'mdast-util-gfm-task-list-item',
      'pele/lazy',
      'mode-watcher',
      'docx',
      'exceljs',
      'fflate',
      'pdfmake/build/pdfmake',
      'pdfmake/build/vfs_fonts',
      'unified',
      'remark-parse',
      'remark-gfm',
      'remark-rehype',
      'rehype-stringify',
      'pdf-lib',
      'pdfjs-dist',
      'pdfjs-dist/web/pdf_viewer.mjs',
      'perfect-freehand',
      'prosemirror-model',
      'react',
      'react-dom',
      'react-dom/client',
      'tailwind-merge',
      'tailwind-variants',
      'y-prosemirror',
      'y-protocols/awareness',
      'yjs'
    ],
    // This workspace package contains Svelte source and must pass through the
    // Svelte compiler instead of esbuild's dependency pre-bundler. Folio's
    // Wasm loader finds its .wasm next to itself (`import.meta.url`), which
    // a pre-bundled copy in .vite/deps doesn't have.
    exclude: ['@mindstream/svelte-kanban', 'folio-codemirror']
  },

  // Vite options tailored for Tauri development.
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: 'ws',
          host,
          port: 1421
        }
      : undefined,
    proxy: devServer ? { '/api': { target: devServer, ws: true } } : undefined,
    // Don't watch src-tauri to avoid full-reload loops.
    watch: {
      ignored: ['**/src-tauri/**']
    },
    fs: {
      allow: [packageJsonPath, workspacePackagesPath, folioPackagePath]
    }
  },

  // The plugin Worker imports `.wasm?component` modules lazily, which needs a
  // code-split ES bundle. Every Worker here is created with `type: 'module'`.
  worker: {
    format: 'es',
    plugins: () => [pluginComponents(), notices.worker()]
  },

  // Make Tauri's env vars visible to the frontend.
  envPrefix: ['VITE_', 'TAURI_ENV_*'],
  build: {
    target:
      process.env.TAURI_ENV_PLATFORM === 'windows' ? 'chrome105' : 'safari13',
    minify: !process.env.TAURI_ENV_DEBUG ? 'esbuild' : false,
    sourcemap: !!process.env.TAURI_ENV_DEBUG,
    // Editor (Crepe/ProseMirror), Excalidraw, pdfjs and pdf-lib chunks are
    // legitimately heavy. We're a desktop app loading from local disk,
    // so further splitting wouldn't change UX. Bumped from the default
    // 500 kB so the warning still fires for genuinely surprising bloat.
    chunkSizeWarningLimit: 2000
  }
});
