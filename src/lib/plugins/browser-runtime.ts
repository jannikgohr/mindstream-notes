/**
 * The bundled Wasm plugins, run in a Worker for builds without the backend.
 *
 * `plugin-runner.ts` owns the Worker and its deadline; this module is what
 * runs inside it. Each call gets a fresh instance, as in the app. There is no
 * memory cap like Wasmtime's, which is acceptable only because these
 * components ship with the app.
 */

import {
  browserHostImports,
  type HostCall,
  type HostEffects
} from './browser-host';
import {
  loadPluginFiles,
  savePluginFiles,
  type StorageChange
} from './browser-storage';
import { loadBrowserTool, type ToolRunner } from './browser-tools';

type HostImports = ReturnType<typeof browserHostImports>;

/** What `scripts/browser/plugin-components.mjs` makes of a `.wasm?component`. */
interface PluginComponent {
  instantiate(
    getCoreModule: (name: string) => Promise<WebAssembly.Module>,
    imports: HostImports
  ): Promise<{ invoke(exportName: string, input: string): string }>;
  getCoreModule(name: string): Promise<WebAssembly.Module>;
  componentImports: string[];
}

interface BundledManifest {
  id?: unknown;
  runtime?: unknown;
  entry?: unknown;
  permissions?: unknown;
  limits?: { timeoutMs?: unknown };
}

export type PluginRequest =
  | {
      /** Correlates a reply with its request. */
      id: number;
      exportName: string;
      /** The input as JSON, which the component takes as is. */
      input: string;
      call: HostCall;
    }
  // The storage changes of a call the page ended, to write before the next.
  | {
      id: number;
      save: {
        dataDirectory: string;
        pluginId: string;
        changes: StorageChange[];
      };
    }
  // The page has seen `ended` and will not end this call's Worker.
  | { id: number; ack: true };

/**
 * The guest's time runs from `started` to `ended`, both taken in the Worker,
 * so neither the Worker's start-up, the write-back of storage nor a busy page
 * counts against the plugin. Times are `Date.now()` in the Worker.
 */
export type PluginResponse =
  | { id: number; started: number }
  // A native tool's run starts and ends, so its time can be credited back.
  | { id: number; tool: 'start' | 'end'; at: number }
  | { id: number; storage: StorageChange }
  | { id: number; ended: number }
  // A native tool crashed and its memory cannot be freed short of the Worker.
  | { id: number; retire: true }
  | { id: number; output: string; effects: HostEffects }
  | { id: number; error: string };

/** `NATIVE_ALLOWANCE` in limits.rs: the most tool time a call gets back. */
export const NATIVE_ALLOWANCE_MS = 30_000;
/** `MIN_TIMEOUT_MS`, `MAX_TIMEOUT_MS` and `DEFAULT_TIMEOUT_MS` in process.rs. */
const TOOL_TIMEOUT_MS = { min: 100, max: 30_000, default: 10_000 };

// Relative to this file, reaching the repo-root `plugins/` dir.
const manifests = import.meta.glob<BundledManifest>(
  '../../../plugins/*/manifest.json',
  { eager: true, import: 'default' }
);
const components = import.meta.glob<PluginComponent>(
  '../../../plugins/*/*.wasm',
  { query: '?component' }
);

const bundled = Object.entries(manifests).flatMap(([path, manifest]) => {
  if (manifest.runtime !== 'wasm' || typeof manifest.id !== 'string') return [];
  const entry = path.replace(/manifest\.json$/, String(manifest.entry));
  return entry in components
    ? [{ id: manifest.id, manifest, load: components[entry] }]
    : [];
});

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

/**
 * A plugin's `limits.timeoutMs`, clamped as the app's `limits::WASM` policy
 * does: 1 s by default, 50 ms to 5 s on request.
 */
export function bundledTimeoutMs(pluginId: string): number {
  const requested = bundled.find((plugin) => plugin.id === pluginId)?.manifest
    .limits?.timeoutMs;
  const ms = typeof requested === 'number' ? requested : 1000;
  return Math.min(Math.max(ms, 50), 5000);
}

/** The text of a `ComponentError` or a thrown value, as the user sees it. */
function failure(error: unknown): string {
  if (error && typeof error === 'object' && 'payload' in error)
    return String(error.payload);
  return error instanceof Error ? error.message : String(error);
}

/**
 * `ExecutionBudget::native_timeout_ms`: the tool's own limit, never past the
 * call's fixed ceiling.
 */
function toolTimeoutMs(requested: number | undefined, ceiling: number): number {
  const left = ceiling - Date.now();
  if (left < TOOL_TIMEOUT_MS.min)
    throw new Error('script exceeded its time budget');
  const ms = Math.min(
    Math.max(requested ?? TOOL_TIMEOUT_MS.default, TOOL_TIMEOUT_MS.min),
    TOOL_TIMEOUT_MS.max
  );
  return Math.min(ms, left);
}

async function invoke(
  { id, exportName, input, call }: Extract<PluginRequest, { call: HostCall }>,
  post: (response: PluginResponse) => void,
  effects: HostEffects
) {
  const plugin = bundled.find((candidate) => candidate.id === call.pluginId);
  if (!plugin)
    throw new Error('scripted plugins are only available in the app');
  const component = await plugin.load();
  const files =
    call.dataDirectory === undefined
      ? undefined
      : await loadPluginFiles(call.dataDirectory, call.pluginId, (change) =>
          post({ id, storage: change })
        );
  let ceiling = Infinity;
  const tools = new Map<string, ToolRunner>();
  if (call.granted.includes('nativeTools.runDeclared'))
    for (const [toolId, binaryName] of Object.entries(
      call.browserTools ?? {}
    )) {
      const run = await loadBrowserTool(binaryName, () =>
        post({ id, retire: true })
      );
      if (run)
        tools.set(toolId, (options) => {
          const timeoutMs = toolTimeoutMs(options.timeoutMs, ceiling);
          post({ id, tool: 'start', at: Date.now() });
          try {
            return run({ ...options, timeoutMs });
          } finally {
            post({ id, tool: 'end', at: Date.now() });
          }
        });
    }
  const imports = browserHostImports(call, effects, files, tools);
  const missing = component.componentImports.filter(
    (name) => !(name in imports)
  );
  if (missing.length > 0)
    throw new Error(
      `plugin "${call.pluginId}" imports ${missing.join(', ')}, which the browser does not provide`
    );
  const started = Date.now();
  ceiling = started + bundledTimeoutMs(call.pluginId) + NATIVE_ALLOWANCE_MS;
  post({ id, started });
  try {
    const instance = await component.instantiate(
      component.getCoreModule,
      imports
    );
    return instance.invoke(exportName, input);
  } finally {
    // Kept whether or not the call succeeds, as the app's writes are. The
    // page writes back the changes of a call it ends, so the Worker writes
    // only once the page can no longer end it halfway through a file.
    const acknowledged =
      files && files.changes.length > 0
        ? new Promise<void>((resolve) => acks.set(id, resolve))
        : undefined;
    post({ id, ended: Date.now() });
    if (acknowledged) {
      await acknowledged;
      await savePluginFiles(call.dataDirectory!, call.pluginId, files!.changes);
    }
  }
}

const acks = new Map<number, () => void>();
let queue = Promise.resolve();

/**
 * Run one export of a bundled plugin and `post` its JSON result. Requests run
 * one at a time, so a call's `started` waits until the call before it is done
 * and its deadline never covers another call's work.
 */
export function handlePluginRequest(
  request: PluginRequest,
  post: (response: PluginResponse) => void
): Promise<void> {
  if ('ack' in request) {
    acks.get(request.id)?.();
    acks.delete(request.id);
    return Promise.resolve();
  }
  queue = queue.then(async () => {
    const effects: HostEffects = { jobs: [], texts: [] };
    try {
      if ('save' in request) {
        const { dataDirectory, pluginId, changes } = request.save;
        await savePluginFiles(dataDirectory, pluginId, changes);
        return post({ id: request.id, output: 'null', effects });
      }
      const output = await invoke(request, post, effects);
      post({ id: request.id, output, effects });
    } catch (error) {
      post({ id: request.id, error: failure(error) });
    }
  });
  return queue;
}
