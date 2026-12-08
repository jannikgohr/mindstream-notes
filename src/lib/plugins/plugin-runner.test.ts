import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { PluginRequest, PluginResponse } from './browser-runtime';
import { resetPluginRunner, runBundledPlugin } from './plugin-runner';

/** A plugin Worker that loads its component and then never answers. */
class HangingWorker {
  static instances: HangingWorker[] = [];
  lastId = 0;
  onmessage: ((event: { data: PluginResponse }) => void) | null = null;
  onerror: ((event: { message: string }) => void) | null = null;
  terminated = false;

  constructor() {
    HangingWorker.instances.push(this);
  }

  postMessage({ id }: PluginRequest) {
    this.lastId = id;
    queueMicrotask(() => this.onmessage?.({ data: { id, started: true } }));
  }

  terminate() {
    this.terminated = true;
  }
}

const TYPST = 'com.mindstream.typst';
const call = (pluginId: string) => ({
  pluginId,
  granted: [],
  notes: [],
  nativeTools: []
});

beforeEach(() => {
  HangingWorker.instances = [];
  vi.stubGlobal('Worker', HangingWorker);
  vi.useFakeTimers();
});
afterEach(() => {
  resetPluginRunner();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it('terminates a call that overruns the clamped manifest timeout', async () => {
  // Typst asks for 20 s; the app's policy allows at most 5 s.
  const first = runBundledPlugin('renderDocument', {}, call(TYPST));
  const queued = runBundledPlugin('renderDocument', {}, call(TYPST));
  const firstFailure = expect(first).rejects.toThrow(
    'script exceeded its time budget'
  );
  const queuedFailure = expect(queued).rejects.toThrow(
    'plugin call was cancelled'
  );
  await vi.advanceTimersByTimeAsync(4999);
  expect(HangingWorker.instances[0].terminated).toBe(false);
  await vi.advanceTimersByTimeAsync(1);
  await firstFailure;
  await queuedFailure;
  expect(HangingWorker.instances[0].terminated).toBe(true);

  void runBundledPlugin('renderDocument', {}, call(TYPST)).catch(() => {});
  expect(HangingWorker.instances).toHaveLength(2);
});

it('fails the pending calls when the Worker itself fails', async () => {
  const pending = runBundledPlugin('renderDocument', {}, call(TYPST));
  HangingWorker.instances[0].onerror?.({ message: 'blocked' });
  await expect(pending).rejects.toThrow('plugin worker failed: blocked');
});

it('credits time a native tool runs back, within the ceiling', async () => {
  const pending = runBundledPlugin('renderDocument', {}, call(TYPST));
  const failure = expect(pending).rejects.toThrow(
    'script exceeded its time budget'
  );
  await vi.advanceTimersByTimeAsync(0);
  const worker = HangingWorker.instances[0];
  const tool = (state: 'start' | 'end') =>
    worker.onmessage?.({ data: { id: worker.lastId, tool: state } });
  // 2 s of the plugin's own 5, then 20 s of Typst compiling.
  await vi.advanceTimersByTimeAsync(2000);
  tool('start');
  await vi.advanceTimersByTimeAsync(20_000);
  tool('end');
  await vi.advanceTimersByTimeAsync(2999);
  expect(worker.terminated).toBe(false);
  // Tool time counts towards the fixed ceiling of 5 s + 30 s, which a
  // tool that never ends reaches.
  tool('start');
  await vi.advanceTimersByTimeAsync(35_000 - 24_999 - 1);
  expect(worker.terminated).toBe(false);
  await vi.advanceTimersByTimeAsync(1);
  await failure;
  expect(worker.terminated).toBe(true);
});
