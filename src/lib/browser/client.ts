import {
  parseResult,
  storageError,
  type ImportProgressMessage,
  type StorageError,
  type StorageMethod,
  type StorageMethods,
  type StorageResponse
} from './protocol';

type Pending = {
  method: StorageMethod;
  resolve: (result: unknown) => void;
  reject: (error: StorageError) => void;
  onPartial?: (partial: unknown) => void;
  timer: ReturnType<typeof setTimeout>;
};

/** Opening runs the migrations, and one can rewrite a large vault's search
 * index. Stopping the worker rolls that back, so the vault would never open. */
const OPEN_TIMEOUT_MS = 10 * 60_000;
/** Storing a file takes longer the larger it is: allow 1 MB a second. */
const FILE_BYTES_PER_MS = 1000;

export class BrowserStorageClient {
  private worker: Worker;
  private nextId = 1;
  private pending = new Map<number, Pending>();
  private closed = false;
  // The worker runs one request at a time, so a request that arrives behind a
  // slow one can't start until it ends. Its deadline has to allow for that, or
  // an ordinary read would time out and terminate a healthy backup.
  private slowUntil = 0;
  private slowRequests = 0;
  /** Hears a running notes import, which reports between its batches. */
  onProgress?: (progress: ImportProgressMessage) => void;
  /** Called when a request left something for a sync to send. */
  onChange?: () => void;
  /** Called while a sync runs, when it brought folders or notes. */
  onPulled?: () => void;
  /** Called once when the worker stops, for whatever reason. */
  onClose?: () => void;

  constructor(
    createWorker = () =>
      new Worker(new URL('./sqlite.worker.ts', import.meta.url), {
        type: 'module'
      }),
    private timeoutMs = 30_000
  ) {
    this.worker = createWorker();
    this.worker.onmessage = (event: MessageEvent<StorageResponse>) => {
      const response = event.data;
      if (!response || typeof response !== 'object') return;
      if ('progress' in response) {
        this.onProgress?.(response.progress);
        return;
      }
      if ('changed' in response) {
        this.onChange?.();
        return;
      }
      if ('pulled' in response) {
        this.onPulled?.();
        return;
      }
      const pending = this.pending.get(response.id);
      if (!pending) return;
      if ('partial' in response) {
        pending.onPartial?.(response.partial);
        return;
      }
      this.pending.delete(response.id);
      clearTimeout(pending.timer);
      if (response.ok === true) {
        if ('json' in response) {
          try {
            const { json, bytes } = response;
            const result = JSON.parse(json);
            pending.resolve(bytes ? { ...result, bytes } : result);
          } catch (error) {
            pending.reject(storageError(error));
          }
        } else {
          pending.resolve(response.result);
        }
      } else {
        const error = storageError(response.error);
        pending.reject(error);
        // A failed VFS installation may have acquired some OPFS handles.
        // Termination releases those before the caller creates a new worker.
        if (pending.method === 'open') this.fail(error);
      }
    };
    this.worker.onerror = (event) =>
      this.fail({
        code: 'worker',
        message: event.message || 'Storage worker failed'
      });
    this.worker.onmessageerror = () =>
      this.fail({
        code: 'worker',
        message: 'Storage worker returned an unreadable message'
      });
  }

  async request<K extends StorageMethod>(
    method: K,
    args: StorageMethods[K]['args'],
    timeoutMs = this.timeoutFor(method, args),
    onPartial?: (partial: unknown) => void
  ): Promise<StorageMethods[K]['result']> {
    if (this.closed)
      throw { code: 'closed', message: 'Storage worker is closed' };
    const id = this.nextId++;
    // A remote request runs beside the queue, so nothing waits behind it.
    const queued = method !== 'remote';
    const behind = queued ? Math.max(0, this.slowUntil - Date.now()) : 0;
    const slow = queued && timeoutMs > this.timeoutMs;
    if (slow) {
      this.slowRequests += 1;
      this.slowUntil = Date.now() + behind + timeoutMs;
    }
    try {
      const result = await new Promise<unknown>((resolve, reject) => {
        const timer = setTimeout(
          () =>
            this.fail({
              code: 'timeout',
              message: 'Storage request timed out'
            }),
          behind + timeoutMs
        );
        this.pending.set(id, { method, resolve, reject, onPartial, timer });
        try {
          const wireArgs =
            method === 'invoke' && args && typeof args === 'object'
              ? { ...(args as Record<string, unknown>), rawJson: true }
              : args;
          this.worker.postMessage({ id, method, args: wireArgs });
        } catch (error) {
          this.fail(storageError(error));
        }
      });
      return parseResult(method, result);
    } finally {
      if (slow) {
        this.slowRequests -= 1;
        if (this.slowRequests === 0) this.slowUntil = 0;
      }
    }
  }

  private timeoutFor<K extends StorageMethod>(
    method: K,
    args: StorageMethods[K]['args']
  ): number {
    if (method === 'open') return OPEN_TIMEOUT_MS;
    const file =
      args && typeof args === 'object' && 'file' in args
        ? args.file
        : undefined;
    return this.timeoutMs + (file ? file.size / FILE_BYTES_PER_MS : 0);
  }

  /** True while a request waits for its answer. */
  get busy() {
    return this.pending.size > 0;
  }

  // True once the worker has been terminated by an error, timeout, or close.
  // A closed client rejects every request, so callers must open a new one.
  get isClosed() {
    return this.closed;
  }

  async close() {
    try {
      await this.request('close', undefined);
    } finally {
      this.dispose();
    }
  }

  dispose() {
    this.fail({ code: 'closed', message: 'Storage worker is closed' });
  }

  private fail(error: StorageError) {
    if (this.closed) return;
    this.closed = true;
    this.worker.terminate();
    for (const pending of this.pending.values()) {
      clearTimeout(pending.timer);
      pending.reject(error);
    }
    this.pending.clear();
    this.onClose?.();
  }
}
