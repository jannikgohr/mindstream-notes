/**
 * What the bundled plugins declare. Page code reads it from here, so the
 * plugins' Wasm, which `browser-runtime.ts` loads, stays in its Worker.
 */

interface BundledManifest {
  id?: unknown;
  runtime?: unknown;
  entry?: unknown;
  permissions?: unknown;
  limits?: { timeoutMs?: unknown };
}

/** `NATIVE_ALLOWANCE` in limits.rs: the most tool time a call gets back. */
export const NATIVE_ALLOWANCE_MS = 30_000;

// Relative to this file, reaching the repo-root `plugins/` dir.
const manifests = import.meta.glob<BundledManifest>(
  '../../../plugins/*/manifest.json',
  { eager: true, import: 'default' }
);

const bundled = Object.entries(manifests).flatMap(([path, manifest]) =>
  manifest.runtime === 'wasm' && typeof manifest.id === 'string'
    ? [
        {
          id: manifest.id,
          manifest,
          /** Path of its component, relative to this folder. */
          entry: path.replace(/manifest\.json$/, String(manifest.entry))
        }
      ]
    : []
);

/**
 * Bundled manifest-only plugins that ask for no permission, such as Callouts.
 * They only switch on code the page already has, so the browser loads them.
 */
const declarative = Object.values(manifests).filter(
  (manifest) =>
    manifest.runtime === 'manifest-only' &&
    Array.isArray(manifest.permissions) &&
    manifest.permissions.length === 0
);

export function bundledDeclarativeManifests(): unknown[] {
  return declarative;
}

/** Raw manifests of the bundled plugins the browser can run. */
export function bundledWasmManifests(): unknown[] {
  return bundled.map((plugin) => plugin.manifest);
}

export function bundledPlugin(id: string) {
  return bundled.find((plugin) => plugin.id === id);
}

/**
 * A plugin's `limits.timeoutMs`, clamped as the app's `limits::WASM` policy
 * does: 1 s by default, 50 ms to 5 s on request.
 */
export function bundledTimeoutMs(pluginId: string): number {
  const requested = bundledPlugin(pluginId)?.manifest.limits?.timeoutMs;
  const ms = typeof requested === 'number' ? requested : 1000;
  return Math.min(Math.max(ms, 50), 5000);
}
