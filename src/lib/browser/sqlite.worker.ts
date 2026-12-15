import { packBackup, unpackBackup, type BackupParts } from './backup-archive';
import { sessionVault } from './credentials';
import { createSavedSessions } from './saved-sessions';
import { browserDeviceName } from './device-name';
import { PickedFiles } from './picked-files';
import { vaultNamespace, type VaultTarget } from './namespace';
import {
  parseRequest,
  STORAGE_METHOD_SCOPE,
  storageError,
  type ImportProgressMessage,
  type RemoteArgs,
  type StorageRequest,
  type StorageResponse
} from './protocol';

interface WasmDatabase {
  invoke(request: unknown, recoveryToken?: string): string;
  remote(request: unknown): Promise<unknown>;
  receipt(noteId: string): string | undefined;
  search(query: string, onHits: (hits: unknown) => void): void;
  backup(): BackupParts;
  import_begin(
    manifest: string,
    entries: string[],
    database: Uint8Array
  ): unknown;
  import_merge(token: string): unknown;
  import_restore(token: string, sameAccount: boolean): boolean;
  import_cleanup(token: string): void;
  import_detect(files: PickedFiles, name: string, single: boolean): unknown;
  import_notes(
    files: PickedFiles,
    name: string,
    options: Record<string, unknown>,
    onProgress: (progress: ImportProgressMessage) => void
  ): unknown;
  prepare_interrupted_write(): void;
  check_interrupted_write(): number;
  verify(): unknown;
  write(body: string): void;
  read(): string | undefined;
  close(): void;
  free(): void;
}
interface WasmModule {
  default(options: { module_or_path: Promise<Response> }): Promise<unknown>;
  set_device_name(name: string): void;
  BrowserDatabase: {
    open(): Promise<WasmDatabase>;
    open_vault(): Promise<WasmDatabase>;
    open_named_vault(id: string): Promise<WasmDatabase>;
    open_test_vault(id: string, language?: string): Promise<WasmDatabase>;
  };
}

const worker = self as unknown as {
  navigator: Pick<Navigator, 'storage' | 'locks' | 'userAgent'>;
  isSecureContext: boolean;
  onmessage: ((event: MessageEvent<unknown>) => void) | null;
  postMessage(message: StorageResponse): void;
};
let database: WasmDatabase | undefined;
let scope: 'proof' | 'vault' = 'proof';
let target: VaultTarget = {};
/** The app's language, for a test vault's sample notes. */
let language: string | undefined;
let releaseOwnership: (() => void) | undefined;

// The build id lets the service worker answer with this build's engine
// after a newer version has taken over. Start fetching and instantiating the
// Wasm module as soon as the worker loads so it overlaps with main-thread
// boot and Web Locks instead of waiting for the first `open` message.
function wasmAssetUrl(name: string): string {
  return new URL(
    `${import.meta.env.BASE_URL.replace(/\/$/, '')}/browser-wasm/${name}?v=${import.meta.env.VITE_APP_BUILD}`,
    self.location.origin
  ).href;
}

let wasmPromise: Promise<WasmModule> | undefined;
function loadWasmModule(): Promise<WasmModule> {
  wasmPromise ??= (async () => {
    const engine = fetch(wasmAssetUrl('storage_bg.wasm'));
    engine.catch(() => {});
    const wasm = (await import(
      /* @vite-ignore */ wasmAssetUrl('storage.js')
    )) as WasmModule;
    await wasm.default({ module_or_path: engine });
    return wasm;
  })().catch((error) => {
    wasmPromise = undefined;
    throw error;
  });
  return wasmPromise;
}

// Kick off immediately in a real browser worker (skip during unit tests if
// self.location is missing).
if (typeof self !== 'undefined' && typeof self.location?.origin === 'string') {
  void loadWasmModule().catch(() => {});
}
/** Remote calls under way. Closing the vault waits for them. */
const remoteCalls = new Set<Promise<unknown>>();
/** Every saved sign-in read and write, in the order they were asked for. */
const savedSessions = createSavedSessions();
/** The vault is closing: remote calls already running end, new ones are
 *  refused. */
let closing = false;

/** Whose saved sign-in this worker keeps: one per vault, see
 *  `forgetVaultState`. */
function vaultId() {
  return sessionVault(target);
}

async function open(reset = false, requestId?: number) {
  if (database) return;
  if (
    !worker.isSecureContext ||
    !worker.navigator.storage?.getDirectory ||
    !worker.navigator.locks ||
    // Some private windows have the API and refuse to use it.
    !(await worker.navigator.storage.getDirectory().then(
      () => true,
      () => false
    ))
  ) {
    throw {
      code: 'unsupported',
      message: 'This browser needs a secure context, OPFS, and Web Locks.'
    };
  }
  // Lock the entire pool, not just a database filename. SAH pools acquire all
  // their handles during installation, including the rollback journal files.
  await new Promise<void>((resolve, reject) => {
    void worker.navigator.locks
      .request(
        scope === 'vault'
          ? vaultNamespace(target).lock
          : 'mindstream:sqlite-proof:pool',
        { mode: 'exclusive', ifAvailable: true },
        async (lock) => {
          if (!lock) {
            reject({
              code: 'databaseBusy',
              message: 'The database is open in another tab.'
            });
            return;
          }
          await new Promise<void>((release) => {
            releaseOwnership = release;
            resolve();
          });
        }
      )
      .catch(reject);
  });
  // Notify the caller as soon as the vault Web Lock is held so the page shell
  // can mount in parallel while Wasm instantiation and OPFS open proceed.
  if (requestId !== undefined) {
    worker.postMessage({ id: requestId, partial: 'lock-acquired' });
  }
  try {
    if (reset) {
      if (!target.testId) throw new Error('Only a test vault can be reset');
      const root = await worker.navigator.storage.getDirectory();
      try {
        await root.removeEntry(vaultNamespace(target).directory, {
          recursive: true
        });
      } catch (error) {
        if (!(error instanceof DOMException && error.name === 'NotFoundError'))
          throw error;
      }
    }
    const wasm = await loadWasmModule();
    wasm.set_device_name(browserDeviceName(worker.navigator.userAgent));
    database = await (scope !== 'vault'
      ? wasm.BrowserDatabase.open()
      : target.testId
        ? wasm.BrowserDatabase.open_test_vault(target.testId, language)
        : target.vaultId
          ? wasm.BrowserDatabase.open_named_vault(target.vaultId)
          : wasm.BrowserDatabase.open_vault());
    if (scope === 'vault') {
      const opened = database;
      await savedSessions.restore(vaultId(), (saved) =>
        opened.remote({ command: 'restore', args: saved })
      );
    }
  } catch (error) {
    releaseOwnership?.();
    releaseOwnership = undefined;
    throw error;
  }
}

/** A request for the sync server, with the saved sign-in kept or dropped as
 *  its outcome says. The session's key never leaves the worker. */
async function remote(args: RemoteArgs): Promise<unknown> {
  const opened = database;
  if (!opened || scope !== 'vault' || closing)
    throw { code: 'closed', message: 'Vault storage has not been opened' };
  const { command, remember } = args;
  const call = () =>
    opened.remote(args.args ? { command, args: args.args } : { command });
  if (command === 'logout')
    return {
      savedSessionKept: !(await savedSessions.signOut(vaultId(), call))
    };
  if (command === 'login' || command === 'signup' || command === 'recover') {
    const { result, remembered } = await savedSessions.signIn(
      vaultId(),
      call as () => Promise<{
        session: { username: string; server_url: string };
        saved: { blob: string; secret: string };
        recovery_key?: string;
      }>,
      (answer) => ({
        username: answer.session.username,
        serverUrl: answer.session.server_url,
        ...answer.saved
      }),
      remember === true
    );
    return {
      session: result.session,
      recovery_key: result.recovery_key,
      remembered
    };
  }
  if (command !== 'sync') return await call();
  const mark = await savedSessions.mark();
  const result = await call();
  if (
    (result as { outcome?: string } | null)?.outcome === 'sessionEnded' &&
    !(await savedSessions.ended(vaultId(), mark))
  )
    // Not the page's current session, so the page must not end it.
    throw new Error('The account changed while this sync ran');
  return result;
}

function startRemote(request: Extract<StorageRequest, { method: 'remote' }>) {
  const call = remote(request.args);
  remoteCalls.add(call);
  call.then(
    (result) => worker.postMessage({ id: request.id, ok: true, result }),
    (error) =>
      worker.postMessage({
        id: request.id,
        ok: false,
        error: storageError(error)
      })
  );
  void call.catch(() => {}).finally(() => remoteCalls.delete(call));
}

/** Let every remote call end, so that nothing else holds the connection. */
async function settleRemoteCalls() {
  await Promise.allSettled([...remoteCalls]);
}

async function handle(request: StorageRequest): Promise<unknown> {
  if (request.method === 'resetTestVault') {
    // Reset is performed by a fresh worker, holding the test pool lock before
    // removing any files. It never opens or deletes the normal/proof pools.
    if (database || releaseOwnership)
      throw {
        code: 'invalidArgument',
        message: 'Reset requires a fresh storage worker'
      };
    scope = 'vault';
    target = { testId: request.args.testId };
    language = request.args.language;
    await open(true);
    return;
  }
  if (request.method === 'open') {
    const requestedScope = request.args?.scope ?? 'proof';
    const requested = {
      testId: request.args?.testId,
      vaultId: request.args?.vaultId
    };
    if (
      database &&
      (scope !== requestedScope ||
        target.testId !== requested.testId ||
        target.vaultId !== requested.vaultId)
    )
      throw {
        code: 'invalidArgument',
        message: 'Storage scope cannot change while open'
      };
    scope = requestedScope;
    target = requested;
    language = request.args?.language;
  }
  if (STORAGE_METHOD_SCOPE[request.method] === 'vault' && scope !== 'vault')
    throw {
      code: 'invalidArgument',
      message: 'Vault storage has not been opened'
    };
  if (STORAGE_METHOD_SCOPE[request.method] === 'proof' && scope !== 'proof')
    throw {
      code: 'invalidArgument',
      message: 'Proof operations require proof storage'
    };
  if (request.method === 'close') {
    closing = true;
    try {
      await settleRemoteCalls();
      database?.close();
      release();
    } finally {
      closing = false;
    }
    return;
  }
  await open(
    false,
    request.method === 'open' && request.args?.notifyLock
      ? request.id
      : undefined
  );
  if (!database) throw new Error('Database did not initialize');
  switch (request.method) {
    case 'open':
      return;
    case 'invoke':
      // Match Tauri's JSON arguments: undefined object fields are omitted,
      // while null remains an explicit clear for partial note updates.
      return database.invoke(
        JSON.parse(
          JSON.stringify({
            command: request.args.command,
            args: request.args.args
          })
        ),
        request.args.recoveryToken
      );
    case 'receipt':
      return database.receipt(request.args.id) ?? null;
    case 'search':
      return database.search(request.args.query, (hits) =>
        worker.postMessage({ id: request.id, partial: hits })
      );
    case 'backup':
      return packBackup(database.backup());
    case 'importBegin': {
      const {
        manifest,
        entries,
        database: snapshot
      } = unpackBackup(
        new Uint8Array(await request.args.archive.arrayBuffer())
      );
      return database.import_begin(manifest, entries, snapshot);
    }
    case 'importMerge':
      return database.import_merge(request.args.token);
    case 'importRestore': {
      closing = true;
      try {
        await settleRemoteCalls();
        const sanitized = database.import_restore(
          request.args.token,
          request.args.sameAccount
        );
        // Rust closed the vault. The page reloads onto the restored data.
        release();
        return sanitized;
      } finally {
        closing = false;
      }
    }
    case 'importCleanup':
      return database.import_cleanup(request.args.token);
    case 'notesDetect': {
      const { source } = request.args;
      return database.import_detect(
        new PickedFiles(source.files),
        source.name,
        source.single
      );
    }
    case 'notesImport': {
      const { source, options } = request.args;
      return database.import_notes(
        new PickedFiles(source.files),
        source.name,
        options,
        (progress) => worker.postMessage({ progress })
      );
    }
    case 'prepareInterruptedWrite':
      return database.prepare_interrupted_write();
    case 'checkInterruptedWrite':
      return database.check_interrupted_write();
    case 'verify':
      return database.verify();
    case 'read':
      return database.read() ?? null;
    case 'write':
      return database.write(request.args.body);
    case 'remote':
      return remote(request.args);
  }
}

function release() {
  database?.free();
  database = undefined;
  releaseOwnership?.();
  releaseOwnership = undefined;
}

// Initialization and every operation run in order, including concurrent
// callers. A remote request runs beside them once the vault is open.
let queue = Promise.resolve();
worker.onmessage = (event) => {
  let remoteRequest: StorageRequest | undefined;
  try {
    const parsed = parseRequest(event.data);
    if (parsed.method === 'remote') remoteRequest = parsed;
  } catch {
    // Reported in order below.
  }
  if (remoteRequest?.method === 'remote') {
    startRemote(remoteRequest);
    return;
  }
  queue = queue.then(async () => {
    let id = 0;
    try {
      if (
        event.data &&
        typeof event.data === 'object' &&
        'id' in event.data &&
        typeof event.data.id === 'number'
      )
        id = event.data.id;
      let request: StorageRequest;
      try {
        request = parseRequest(event.data);
      } catch {
        throw { code: 'invalidArgument', message: 'Invalid storage request' };
      }
      const result = await handle(request);
      if (request.method === 'invoke') {
        if (request.args.rawJson) {
          worker.postMessage({
            id: request.id,
            ok: true,
            json: result as string
          });
        } else {
          worker.postMessage({
            id: request.id,
            ok: true,
            result: JSON.parse(result as string)
          });
        }
      } else {
        worker.postMessage({ id: request.id, ok: true, result });
      }
    } catch (error) {
      worker.postMessage({ id, ok: false, error: storageError(error) });
    }
  });
};
