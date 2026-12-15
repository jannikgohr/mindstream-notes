import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { PluginRequest, PluginResponse } from './browser-runtime';
import type { StorageChange } from './browser-storage';
import {
  PLUGIN_WORKER_IDLE_MS,
  resetPluginRunner,
  runBundledPlugin
} from './plugin-runner';

const effects = { jobs: [], texts: [] };

/**
 * A plugin Worker that loads its component and then never answers. A busy
 * page handles the guest's start `delay` ms after the Worker reported it.
 */
class HangingWorker {
  static instances: HangingWorker[] = [];
  static delay = 0;
  requests: PluginRequest[] = [];
  lastId = 0;
  onmessage: ((event: { data: PluginResponse }) => void) | null = null;
  onerror: ((event: { message: string }) => void) | null = null;
  terminated = false;

  constructor() {
    HangingWorker.instances.push(this);
  }

  postMessage(request: PluginRequest) {
    this.requests.push(request);
    if ('ack' in request) return;
    if ('save' in request) {
      const reply = { id: request.id, output: 'null', effects };
      return queueMicrotask(() => this.send(reply));
    }
    const { id } = request;
    this.lastId = id;
    const started = Date.now();
    const deliver = () => this.onmessage?.({ data: { id, started } });
    if (HangingWorker.delay === 0) queueMicrotask(deliver);
    else setTimeout(deliver, HangingWorker.delay);
  }

  send(data: PluginResponse) {
    this.onmessage?.({ data });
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
  HangingWorker.delay = 0;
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
    worker.send({ id: worker.lastId, tool: state, at: Date.now() });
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

it('counts the deadline from when the Worker started the guest', async () => {
  HangingWorker.delay = 3000;
  const pending = runBundledPlugin('renderDocument', {}, call(TYPST));
  const failure = expect(pending).rejects.toThrow(
    'script exceeded its time budget'
  );
  await vi.advanceTimersByTimeAsync(4999);
  expect(HangingWorker.instances[0].terminated).toBe(false);
  await vi.advanceTimersByTimeAsync(1);
  await failure;
  expect(HangingWorker.instances[0].terminated).toBe(true);
});

it('keeps the storage writes a call made before it overran', async () => {
  const withData = { ...call(TYPST), dataDirectory: 'vault-1' };
  const first = runBundledPlugin('renderDocument', {}, withData);
  const failure = expect(first).rejects.toThrow(
    'script exceeded its time budget'
  );
  await vi.advanceTimersByTimeAsync(0);
  const worker = HangingWorker.instances[0];
  const write: StorageChange = { kind: 'write', path: ['a.txt'], text: 'one' };
  const remove: StorageChange = { kind: 'delete', path: ['old'] };
  worker.send({ id: worker.lastId, storage: write });
  worker.send({ id: worker.lastId, storage: remove });
  await vi.advanceTimersByTimeAsync(5000);
  await failure;

  // A fresh Worker writes them before it runs the next call.
  const next = HangingWorker.instances[1];
  expect(next.requests).toEqual([
    {
      id: expect.any(Number),
      save: {
        dataDirectory: 'vault-1',
        pluginId: TYPST,
        changes: [write, remove]
      }
    }
  ]);
  void runBundledPlugin('renderDocument', {}, withData).catch(() => {});
  expect(HangingWorker.instances).toHaveLength(2);
  expect(next.requests[1]).toMatchObject({ exportName: 'renderDocument' });
});

it('stops the clock once the guest returns, while its writes are saved', async () => {
  const pending = runBundledPlugin('renderDocument', {}, call(TYPST));
  await vi.advanceTimersByTimeAsync(0);
  const worker = HangingWorker.instances[0];
  worker.send({ id: worker.lastId, ended: Date.now() });
  // The Worker writes back only once the page has stopped the clock.
  expect(worker.requests.at(-1)).toEqual({ id: worker.lastId, ack: true });
  await vi.advanceTimersByTimeAsync(60_000);
  expect(worker.terminated).toBe(false);
  worker.send({
    id: worker.lastId,
    output: '42',
    effects
  });
  expect(await pending).toBe(42);
});

it('fails a call whose guest returned past its deadline, keeping the Worker', async () => {
  HangingWorker.delay = 3000;
  const pending = runBundledPlugin('renderDocument', {}, call(TYPST));
  const failure = expect(pending).rejects.toThrow(
    'script exceeded its time budget'
  );
  await vi.advanceTimersByTimeAsync(3000);
  const worker = HangingWorker.instances[0];
  // The page is busy: the guest returned 6 s in, its message lands at 4 s.
  worker.send({ id: worker.lastId, ended: Date.now() + 3000 });
  await vi.advanceTimersByTimeAsync(10_000);
  expect(worker.terminated).toBe(false);
  worker.send({ id: worker.lastId, output: '1', effects });
  await failure;
});

it('ends a call whose guest starts a tool with no time left', async () => {
  HangingWorker.delay = 3000;
  const pending = runBundledPlugin('renderDocument', {}, call(TYPST));
  const failure = expect(pending).rejects.toThrow(
    'script exceeded its time budget'
  );
  await vi.advanceTimersByTimeAsync(3000);
  const worker = HangingWorker.instances[0];
  worker.send({ id: worker.lastId, tool: 'start', at: Date.now() + 2500 });
  await failure;
  expect(worker.terminated).toBe(true);
});

it('retires a Worker whose tool crashed once its calls are done', async () => {
  const first = runBundledPlugin('renderDocument', {}, call(TYPST));
  const second = runBundledPlugin('renderDocument', {}, call(TYPST));
  await vi.advanceTimersByTimeAsync(0);
  const worker = HangingWorker.instances[0];
  const [a, b] = worker.requests.map((request) => request.id);
  worker.send({ id: a, retire: true });
  worker.send({ id: a, output: '1', effects });
  expect(await first).toBe(1);
  expect(worker.terminated).toBe(false);
  worker.send({ id: b, output: '2', effects });
  expect(await second).toBe(2);
  expect(worker.terminated).toBe(true);
  void runBundledPlugin('renderDocument', {}, call(TYPST)).catch(() => {});
  expect(HangingWorker.instances).toHaveLength(2);
});

it('terminates an idle plugin Worker after the idle grace period and respawns on demand', async () => {
  const first = runBundledPlugin('renderDocument', {}, call(TYPST));
  await vi.advanceTimersByTimeAsync(0);
  const worker = HangingWorker.instances[0];
  worker.send({ id: worker.lastId, output: '1', effects });
  expect(await first).toBe(1);

  // A follow-up call before the idle timeout keeps the same Worker alive.
  await vi.advanceTimersByTimeAsync(PLUGIN_WORKER_IDLE_MS - 1);
  expect(worker.terminated).toBe(false);

  const second = runBundledPlugin('renderDocument', {}, call(TYPST));
  await vi.advanceTimersByTimeAsync(0);
  expect(HangingWorker.instances).toHaveLength(1);
  worker.send({ id: worker.lastId, output: '2', effects });
  expect(await second).toBe(2);

  // Full idle grace period after the last call terminates the Worker.
  await vi.advanceTimersByTimeAsync(PLUGIN_WORKER_IDLE_MS - 1);
  expect(worker.terminated).toBe(false);
  await vi.advanceTimersByTimeAsync(1);
  expect(worker.terminated).toBe(true);

  // The next call spawns a fresh Worker transparently.
  const third = runBundledPlugin('renderDocument', {}, call(TYPST));
  await vi.advanceTimersByTimeAsync(0);
  expect(HangingWorker.instances).toHaveLength(2);
  const next = HangingWorker.instances[1];
  next.send({ id: next.lastId, output: '3', effects });
  expect(await third).toBe(3);
});
