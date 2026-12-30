/**
 * Runs the bundled Wasm plugins in one Worker per plugin, under the deadline
 * the app gives them.
 *
 * A Wasm call cannot be interrupted from outside, so an overrun terminates the
 * plugin's Worker, the way Wasmtime's epoch deadline stops the guest in the
 * app. Calls queued behind it are cancelled with it, and the next call starts
 * a fresh Worker, which first writes back the storage changes the ended call
 * made, as the app keeps them. The deadline counts the guest's own time as
 * the Worker measures it. Time a native tool runs is credited back, within a
 * fixed ceiling, as `ExecutionBudget` does in `limits.rs`.
 */

import type { HostCall, HostEffects } from './browser-host';
import type { PluginRequest, PluginResponse } from './browser-runtime';
import type { StorageChange } from './browser-storage';
import { bundledTimeoutMs, NATIVE_ALLOWANCE_MS } from './bundled-manifests';

interface Pending {
  resolve(result: { output: string; effects: HostEffects }): void;
  reject(error: Error): void;
  /** The guest started, at this time in the Worker. */
  start(at: number): void;
  /** A native tool started or ended. */
  tool(running: boolean, at: number): void;
  /** The guest returned, at this time in the Worker. */
  end(at: number): void;
  /** The guest returned past its deadline, so the reply is a failure. */
  late?: boolean;
  /** What the call wrote so far, to write back if the call is ended. */
  changes: StorageChange[];
  timer?: ReturnType<typeof setTimeout>;
  ceiling?: ReturnType<typeof setTimeout>;
}

function stopTimers(entry: Pending): void {
  clearTimeout(entry.timer);
  clearTimeout(entry.ceiling);
}

/**
 * How long an idle bundled-plugin Worker stays warm before it is terminated.
 *
 * Bundled Wasm plugins (such as Typst's compiler) hold a dedicated V8 worker
 * isolate and compiled Wasm linear memory. Keeping them warm for a minute
 * absorbs interactive bursts while reclaiming tens of megabytes once the user
 * moves away from plugin notes.
 */
export const PLUGIN_WORKER_IDLE_MS = 60_000;

interface Running {
  worker: Worker;
  pending: Map<number, Pending>;
  /** The notes it was last sent, which the next call need not send again. */
  notes?: HostCall['notes'];
  /** Its native tool crashed: end it once it has nothing left to do. */
  retire?: boolean;
  idleTimer?: ReturnType<typeof setTimeout>;
}

const workers = new Map<string, Running>();
let nextId = 1;

function clearIdleTimer(running: Running): void {
  if (running.idleTimer !== undefined) {
    clearTimeout(running.idleTimer);
    running.idleTimer = undefined;
  }
}

function scheduleIdleTeardown(pluginId: string, running: Running): void {
  clearIdleTimer(running);
  if (running.pending.size > 0) return;
  running.idleTimer = setTimeout(() => {
    running.idleTimer = undefined;
    if (workers.get(pluginId) === running && running.pending.size === 0) {
      kill(pluginId, 'plugin worker idle');
    }
  }, PLUGIN_WORKER_IDLE_MS);
}

function spawn(pluginId: string): Running {
  const existing = workers.get(pluginId);
  if (existing) return existing;
  const running: Running = {
    worker: new Worker(new URL('./plugin-worker.ts', import.meta.url), {
      type: 'module'
    }),
    pending: new Map()
  };
  running.worker.onmessage = ({ data }: MessageEvent<PluginResponse>) => {
    const entry = running.pending.get(data.id);
    if (!entry) return;
    if ('started' in data) return entry.start(data.started);
    if ('tool' in data) return entry.tool(data.tool === 'start', data.at);
    if ('storage' in data) return void entry.changes.push(data.storage);
    if ('ended' in data) return entry.end(data.ended);
    if ('retire' in data) return void (running.retire = true);
    running.pending.delete(data.id);
    stopTimers(entry);
    if (entry.late) entry.reject(new Error('script exceeded its time budget'));
    else if ('output' in data)
      entry.resolve({ output: data.output, effects: data.effects });
    else entry.reject(new Error(data.error));
    // A crashed compiler's memory stays with its Worker's module map.
    if (running.retire && running.pending.size === 0)
      kill(pluginId, 'plugin call was cancelled');
    else if (running.pending.size === 0)
      scheduleIdleTeardown(pluginId, running);
  };
  // A Worker that fails to load must not leave its callers waiting forever.
  running.worker.onerror = (event) =>
    kill(pluginId, `plugin worker failed: ${event.message}`);
  workers.set(pluginId, running);
  return running;
}

/** Terminate a plugin's Worker and reject everything it was carrying. */
function kill(pluginId: string, reason: string): void {
  const running = workers.get(pluginId);
  if (!running) return;
  clearIdleTimer(running);
  workers.delete(pluginId);
  running.worker.terminate();
  for (const entry of running.pending.values()) {
    stopTimers(entry);
    entry.reject(new Error(reason));
  }
}

/** Write back the storage changes of a call whose Worker was ended. */
function saveChanges(call: HostCall, changes: StorageChange[]): void {
  if (call.dataDirectory === undefined || changes.length === 0) return;
  const running = spawn(call.pluginId);
  clearIdleTimer(running);
  const { worker, pending } = running;
  const id = nextId++;
  const lost = (error: Error) =>
    console.warn('[plugins] storage changes of an ended call were lost', error);
  pending.set(id, {
    resolve() {},
    reject: lost,
    start() {},
    tool() {},
    end() {},
    changes: []
  });
  const request: PluginRequest = {
    id,
    save: {
      dataDirectory: call.dataDirectory,
      pluginId: call.pluginId,
      changes
    }
  };
  worker.postMessage(request);
}

/** Run one export of a bundled plugin with `input` and return its JSON result. */
export async function runBundledPlugin(
  exportName: string,
  input: unknown,
  call: HostCall
): Promise<unknown> {
  return (await runBundledPluginWithEffects(exportName, input, call)).output;
}

/** {@link runBundledPlugin}, also returning what the call asked the host to do. */
export async function runBundledPluginWithEffects(
  exportName: string,
  input: unknown,
  call: HostCall
): Promise<{ output: unknown; effects: HostEffects }> {
  const running = spawn(call.pluginId);
  clearIdleTimer(running);
  const { worker, pending } = running;
  const id = nextId++;
  const request: PluginRequest = {
    id,
    exportName,
    input: JSON.stringify(input),
    call: call.notes === running.notes ? { ...call, notes: undefined } : call
  };
  const timeout = bundledTimeoutMs(call.pluginId);
  const result = await new Promise<{ output: string; effects: HostEffects }>(
    (resolve, reject) => {
      const overrun = () => {
        pending.delete(id);
        stopTimers(entry);
        reject(new Error('script exceeded its time budget'));
        kill(call.pluginId, 'plugin call was cancelled');
        saveChanges(call, entry.changes);
      };
      const after = (at: number, ms: number) =>
        setTimeout(overrun, Math.max(0, at + ms - Date.now()));
      // The plugin's own time left, and when it last started counting.
      let left = timeout;
      let since = 0;
      let ceiling = Infinity;
      const entry: Pending = {
        resolve,
        reject,
        changes: [],
        start(at) {
          since = at;
          ceiling = at + timeout + NATIVE_ALLOWANCE_MS;
          entry.timer = after(at, left);
          entry.ceiling = after(at, timeout + NATIVE_ALLOWANCE_MS);
        },
        tool(running, at) {
          clearTimeout(entry.timer);
          if (running) {
            left -= at - since;
            if (left < 0) overrun();
            return;
          }
          since = at;
          entry.timer = after(at, left);
        },
        end(at) {
          stopTimers(entry);
          worker.postMessage({ id, ack: true } satisfies PluginRequest);
          // The Worker may still be writing back storage, so it runs on.
          entry.late = at - since > left || at > ceiling;
        }
      };
      pending.set(id, entry);
      worker.postMessage(request);
      running.notes = call.notes;
    }
  );
  return { output: JSON.parse(result.output), effects: result.effects };
}

/** Terminate every plugin Worker. For tests. */
export function resetPluginRunner(): void {
  for (const pluginId of [...workers.keys()])
    kill(pluginId, 'plugin call was cancelled');
}
