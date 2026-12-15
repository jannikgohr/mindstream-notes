/**
 * Reads a plugin's bundled text assets (docs `.md`, icon `.svg`, …) behind one
 * API, over two backends:
 *
 *   - **Tauri** — the backend reads the file from the plugin dir, path-guarded
 *     (`plugins_read_file`).
 *   - **browser build** — there is no filesystem, so the bundled core plugins'
 *     assets are pulled in at build time via `import.meta.glob(..?raw)`. Only
 *     bundled core plugins are present in a browser build; third-party plugins
 *     never reach it (they need the Tauri filesystem).
 *
 * Consumed by `docs-loader.ts` (markdown sections), `plugin-assets.ts` (SVG
 * icons), and plugin-owned iframe preview modules.
 */

import { isTauri } from '$lib/api/core';
import { pluginsReadFile } from '$lib/api/plugins';

// Globs are relative to this file (src/lib/plugins/), reaching the repo-root
// `plugins/` dir the same way load.ts imports the bundled manifest. Kept lazy
// so startup never pays for bundled plugin docs/manifests until a browser
// caller actually reads a plugin file (Tauri reads from disk via IPC).
const manifestLoaders = import.meta.glob<{
  id?: string;
  default?: { id?: string };
}>('../../../plugins/*/manifest.json');
const assetLoaders = import.meta.glob<string>(
  '../../../plugins/*/**/*.{css,html,js,md,mjs,svg}',
  { query: '?raw', import: 'default' }
);

/** Extract `<folder>` and the plugin-relative path from a globbed file path. */
function splitPluginPath(path: string): { folder: string; rel: string } | null {
  const m = /\/plugins\/([^/]+)\/(.+)$/.exec(path);
  return m ? { folder: m[1], rel: m[2] } : null;
}

/** `<folder>/<relPath>` → lazy raw file loader, indexed by path without loading bytes. */
const assetLoaderByKey: Record<string, () => Promise<string>> = (() => {
  const out: Record<string, () => Promise<string>> = {};
  for (const [path, loader] of Object.entries(assetLoaders)) {
    const split = splitPluginPath(path);
    if (split) out[`${split.folder}/${split.rel}`] = loader;
  }
  return out;
})();

let folderByIdPromise: Promise<Record<string, string>> | null = null;

/** plugin id → its bundling folder name, resolved lazily on first browser read. */
function loadFolderById(): Promise<Record<string, string>> {
  folderByIdPromise ??= Promise.all(
    Object.entries(manifestLoaders).map(async ([path, load]) => {
      const split = splitPluginPath(path);
      if (!split) return null;
      const mod = await load();
      const id = mod.default?.id ?? mod.id;
      return typeof id === 'string' ? ([id, split.folder] as const) : null;
    })
  ).then((entries) => {
    const out: Record<string, string> = {};
    for (const entry of entries) {
      if (entry) out[entry[0]] = entry[1];
    }
    return out;
  });
  return folderByIdPromise;
}

/** Read one exact plugin-relative file, or `null` if absent. */
export async function readPluginFile(
  pluginId: string,
  rel: string
): Promise<string | null> {
  if (isTauri()) return pluginsReadFile(pluginId, rel);
  const folderById = await loadFolderById();
  const folder = folderById[pluginId];
  if (!folder) return null;
  const load = assetLoaderByKey[`${folder}/${rel}`];
  return load ? load() : null;
}
