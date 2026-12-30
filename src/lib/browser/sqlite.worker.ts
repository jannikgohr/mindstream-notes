import { unpackBackup } from './backup-archive';
import { forgetSession, sessionVault } from './credentials';
import { createSavedSessions } from './saved-sessions';
import { browserDeviceName } from './device-name';
import { PickedFiles } from './picked-files';
import { vaultNamespace, type VaultTarget } from './namespace';
import type { UpdateNoteInput } from '../api/notes';
import { signedOutRemoteOutcome } from './remote-gate';
import { wasmAssetUrl } from './wasm-asset';
import {
  parseRequest,
  STORAGE_METHOD_SCOPE,
  storageError,
  type ImportProgressMessage,
  type RemoteArgs,
  type StorageRequest,
  type StorageResponse
} from './protocol';

interface FetchedFile {
  json: string;
  bytes: Uint8Array;
}
interface WasmDatabase {
  invoke(requestJson: string, recoveryToken?: string): string;
  invoke_with_file(requestJson: string, file: Blob): string;
  fetch_file(noteId: string, id: string): FetchedFile;
  remote?(
    requestJson: string,
    onPulled: (settled: boolean) => void
  ): Promise<unknown>;
  changed(): boolean;
  receipt(noteId: string): string | undefined;
  search_start(query: string, filtersJson: string): void;
  search_step(onHits: (hits: unknown) => void): boolean;
  search_end(): void;
  settle_search(): boolean;
  backup(): Uint8Array;
  import_begin(
    manifest: string,
    entries: string[],
    database: Uint8Array
  ): unknown;
  import_merge(token: string): unknown;
  import_restore(token: string, sameAccount: boolean): boolean;
  import_cleanup(token: string): void;
  prepare_interrupted_write(): void;
  check_interrupted_write(): number;
  verify(): unknown;
  write(body: string): void;
  read(): string | undefined;
  pause(): void;
  resume(): Promise<void>;
  staged_token(): string | undefined;
  take_import_receipt(token: string): unknown;
  close(): void;
  free(): void;
}
interface ImportWasmModule {
  default(options: { module_or_path: Promise<Response> }): Promise<unknown>;
  import_detect(files: PickedFiles, name: string, single: boolean): unknown;
  import_notes(
    directory: string,
    vfsName: string,
    files: PickedFiles,
    name: string,
    optionsJson: string,
    onProgress: (progress: ImportProgressMessage) => void,
    receiptToken?: string
  ): Promise<unknown>;
}
interface WasmModule {
  default(options: { module_or_path: Promise<Response> }): Promise<unknown>;
  set_device_name(name: string): void;
  BrowserDatabase: {
    open(): Promise<WasmDatabase>;
    open_vault(): Promise<WasmDatabase>;
    open_named_vault(id: string): Promise<WasmDatabase>;
    open_test_vault(id: string, language?: string): Promise<WasmDatabase>;
    open_for_handoff(
      scope: string,
      vaultId?: string,
      testId?: string,
      language?: string,
      stagedToken?: string
    ): Promise<WasmDatabase>;
  };
}

const worker = self as unknown as {
  navigator: Pick<Navigator, 'storage' | 'locks' | 'userAgent'>;
  isSecureContext: boolean;
  onmessage: ((event: MessageEvent<unknown>) => void) | null;
  postMessage(message: StorageResponse, transfer?: Transferable[]): void;
};
let database: WasmDatabase | undefined;
let scope: 'proof' | 'vault' = 'proof';
let target: VaultTarget = {};
/** The app's language, for a test vault's sample notes. */
let language: string | undefined;
let releaseOwnership: (() => void) | undefined;

// Start fetching and instantiating the Wasm module as soon as the worker loads
// so it overlaps with main-thread boot and Web Locks instead of waiting for the
// first `open` message.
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
/** Restoring a saved session runs in the background so `open` and `load_tree`
 *  never wait on IndexedDB; every `remote` call awaits it before proceeding. */
let restoringSession: Promise<void> | undefined;
/** True when a prior session restore failed transiently (e.g. offline sync
 *  Wasm download or an import/close interrupting the handoff) so the saved
 *  credentials were preserved and should be retried on the next remote call. */
let sessionRestoreNeeded = false;
/** Lazy-loaded notes importer Wasm, fetched only when the user imports notes. */
let importWasmPromise: Promise<ImportWasmModule> | undefined;
/** True once the sync-enabled storage engine has taken over the OPFS pool. */
let syncEngineLoaded = false;
let syncWasmPromise: Promise<WasmModule> | undefined;
let ensuringSync: Promise<void> | undefined;
let logoutGeneration = 0;
let upgradeGeneration = 0;
const cancelUpgradeWaiters = new Set<() => void>();

/** Distinguishes sync Wasm download / handoff / shutdown failures from
 *  rejected credentials so `savedSessions.restore` never forgets a valid
 *  remembered sign-in on a transient failure. */
class SyncUnavailableError extends Error {
  readonly cause: unknown;
  constructor(cause: unknown) {
    super('Sync engine unavailable');
    this.cause = cause;
  }
}

function cancelPendingUpgrade(): void {
  upgradeGeneration++;
  for (const cancel of cancelUpgradeWaiters) cancel();
  cancelUpgradeWaiters.clear();
}

function loadSyncWasm(): Promise<WasmModule> {
  syncWasmPromise ??= (async () => {
    const engine = fetch(wasmAssetUrl('storage-sync_bg.wasm'));
    engine.catch(() => {});
    const syncWasm = (await import(
      /* @vite-ignore */ wasmAssetUrl('storage-sync.js')
    )) as WasmModule;
    await syncWasm.default({ module_or_path: engine });
    return syncWasm;
  })().catch((err) => {
    syncWasmPromise = undefined;
    throw err;
  });
  return syncWasmPromise;
}

function openVaultOn(wasm: WasmModule): Promise<WasmDatabase> {
  return scope !== 'vault'
    ? wasm.BrowserDatabase.open()
    : target.testId
      ? wasm.BrowserDatabase.open_test_vault(target.testId, language)
      : target.vaultId
        ? wasm.BrowserDatabase.open_named_vault(target.vaultId)
        : wasm.BrowserDatabase.open_vault();
}

/**
 * Upgrade the worker from the slim local-only `storage` Wasm to the full
 * `storage-sync` Wasm the first time sync/auth/sharing is actually needed.
 * Handing the OPFS pool over inside the serialized `queue` guarantees no
 * storage `invoke` races the pause/reopen, while cancellable pre-queue waiting
 * prevents deadlocking with `close`, `notesImport`, or `importRestore`.
 */
function ensureSyncEngine(): Promise<void> {
  if (syncEngineLoaded) return Promise.resolve();
  if (closing || !database) {
    return Promise.reject({
      code: 'closed',
      message: 'Vault storage is closing'
    });
  }
  if (!ensuringSync) {
    const gen = upgradeGeneration;
    ensuringSync = (async () => {
      let onCancel: (() => void) | undefined;
      const cancelled = new Promise<never>((_, reject) => {
        onCancel = () =>
          reject({ code: 'closed', message: 'Vault storage is closing' });
        cancelUpgradeWaiters.add(onCancel);
      });
      const stopListeningForCancel = () => {
        if (onCancel) {
          cancelUpgradeWaiters.delete(onCancel);
          onCancel = undefined;
        }
      };
      try {
        const syncLoad = loadSyncWasm();
        syncLoad.catch(() => {});
        const syncWasm = await Promise.race([syncLoad, cancelled]);
        if (closing || gen !== upgradeGeneration || !database) {
          throw { code: 'closed', message: 'Vault storage is closing' };
        }
        syncWasm.set_device_name(browserDeviceName(worker.navigator.userAgent));
        // Serialize the OPFS pool handoff behind any in-flight storage request.
        // Keeping `onCancel` registered until the handoff actually starts on
        // `queue` ensures an exclusive op (`close`, `importRestore`,
        // `notesImport`) ahead of it in `queue` can abort the wait rather than
        // deadlocking in `settleRemoteCalls()`.
        const handoff = queue.then(async () => {
          if (syncEngineLoaded) return;
          if (closing || gen !== upgradeGeneration || !database) {
            throw { code: 'closed', message: 'Vault storage is closing' };
          }
          stopListeningForCancel();
          const previous = database;
          const staged = previous.staged_token();
          previous.pause();
          try {
            const upgraded = await syncWasm.BrowserDatabase.open_for_handoff(
              scope,
              target.vaultId,
              target.testId,
              language,
              staged
            );
            previous.free();
            database = upgraded;
            syncEngineLoaded = true;
            // Allow the superseded slim Wasm module and its linear memory to be GC'd.
            wasmPromise = undefined;
          } catch (err) {
            try {
              await previous.resume();
            } catch (resumeErr) {
              release();
              throw resumeErr;
            }
            throw err;
          }
        });
        queue = handoff.catch(() => {});
        await Promise.race([handoff, cancelled]);
      } finally {
        stopListeningForCancel();
      }
    })().catch((err) => {
      ensuringSync = undefined;
      throw err;
    });
  }
  return ensuringSync;
}

const treePulled = (settled: boolean) =>
  worker.postMessage({ pulled: settled });

function startSessionRestore(): Promise<void> {
  const restoreGen = logoutGeneration;
  const pending = savedSessions
    .restore(
      vaultId(),
      async (saved) => {
        if (logoutGeneration !== restoreGen) {
          throw new SyncUnavailableError({
            code: 'closed',
            message: 'Signed out'
          });
        }
        try {
          await ensureSyncEngine();
        } catch (error) {
          throw new SyncUnavailableError(error);
        }
        const opened = database;
        if (logoutGeneration !== restoreGen || !opened?.remote || closing) {
          throw new SyncUnavailableError({
            code: 'closed',
            message: 'Vault storage has not been opened'
          });
        }
        return opened.remote(
          JSON.stringify({ command: 'restore', args: saved }),
          treePulled
        );
      },
      (error) => !(error instanceof SyncUnavailableError)
    )
    .then((settled) => {
      if (logoutGeneration === restoreGen) {
        sessionRestoreNeeded = !settled;
      }
    });
  restoringSession = pending;
  pending.catch(() => {});
  return pending;
}

function loadImportWasm(): Promise<ImportWasmModule> {
  if (!importWasmPromise) {
    importWasmPromise = (async () => {
      const engine = fetch(wasmAssetUrl('import_bg.wasm'));
      engine.catch(() => {});
      const mod = (await import(
        /* @vite-ignore */ wasmAssetUrl('import.js')
      )) as ImportWasmModule;
      await mod.default({ module_or_path: engine });
      return mod;
    })().catch((err) => {
      importWasmPromise = undefined;
      throw err;
    });
  }
  return importWasmPromise;
}

/** Rust reads the arguments as JSON, and a state in them as a number array. */
function jsonArgs(args: unknown): unknown {
  const input = (args as { input?: UpdateNoteInput } | undefined)?.input;
  return input?.yrs_state instanceof Uint8Array
    ? {
        ...(args as object),
        input: { ...input, yrs_state: Array.from(input.yrs_state) }
      }
    : args;
}

function vaultVfsName(): string {
  if (target.testId) return `mindstream-test-${target.testId}`;
  if (target.vaultId) return `mindstream-vault-${target.vaultId}`;
  return 'mindstream-vault';
}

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
    database = await openVaultOn(wasm);
    if (scope === 'vault') {
      void startSessionRestore();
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
  const { command, remember } = args;
  const startLogoutGen = logoutGeneration;
  if (command === 'logout' && !syncEngineLoaded) {
    if (!database || scope !== 'vault' || closing)
      throw { code: 'closed', message: 'Vault storage has not been opened' };
    logoutGeneration++;
    sessionRestoreNeeded = false;
    cancelPendingUpgrade();
    if (restoringSession) {
      // A restore may be awaiting an active OPFS handoff that holds
      // `savedSessions`'s queue. Clear IndexedDB directly so logout cannot
      // stall before removing remembered credentials; incrementing
      // `logoutGeneration` prevents that restore from signing back in.
      let forgotten = true;
      try {
        await forgetSession(vaultId());
      } catch (error) {
        console.warn('[auth] the saved sign-in could not be removed', error);
        forgotten = false;
      }
      return { savedSessionKept: !forgotten };
    }
    return {
      savedSessionKept: !(await savedSessions.signOut(
        vaultId(),
        async () => undefined
      ))
    };
  }
  if (restoringSession) {
    const pending = restoringSession;
    await pending;
    if (restoringSession === pending) restoringSession = undefined;
  }
  if (
    command !== 'logout' &&
    logoutGeneration === startLogoutGen &&
    sessionRestoreNeeded &&
    database &&
    scope === 'vault' &&
    !closing
  ) {
    const retry = startSessionRestore();
    await retry;
    if (restoringSession === retry) restoringSession = undefined;
  }
  if (!database || scope !== 'vault' || closing)
    throw { code: 'closed', message: 'Vault storage has not been opened' };
  if (command === 'session' && sessionRestoreNeeded)
    throw {
      code: 'worker',
      message: 'The saved sign-in could not be restored yet'
    };
  // Signed-out vaults stay on the slim storage engine without downloading the
  // sync Wasm just to report "not signed in" or null.
  if (!syncEngineLoaded) {
    const gated = signedOutRemoteOutcome(command, args.args);
    if (gated.handled) {
      if (gated.ok) return gated.result;
      throw gated.error;
    }
    if (command !== 'logout' && logoutGeneration !== startLogoutGen)
      throw { code: 'closed', message: 'Signed out' };
    await ensureSyncEngine();
  }
  const opened = database;
  if (!opened?.remote || scope !== 'vault' || closing)
    throw { code: 'closed', message: 'Vault storage has not been opened' };
  if (
    command !== 'logout' &&
    command !== 'session' &&
    logoutGeneration !== startLogoutGen
  ) {
    throw { code: 'closed', message: 'Signed out' };
  }
  const call = () =>
    opened.remote!(
      JSON.stringify(args.args ? { command, args: args.args } : { command }),
      treePulled
    );
  if (command === 'logout') {
    logoutGeneration++;
    sessionRestoreNeeded = false;
    return {
      savedSessionKept: !(await savedSessions.signOut(vaultId(), call))
    };
  }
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
    sessionRestoreNeeded = false;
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
  void call
    .catch(() => {})
    .finally(() => {
      remoteCalls.delete(call);
      settleSearchLater();
    });
}

/** Let every remote call end, so that nothing else holds the connection. */
async function settleRemoteCalls() {
  if (restoringSession) {
    await restoringSession.catch(() => {});
    restoringSession = undefined;
  }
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
    cancelPendingUpgrade();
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
    case 'invoke': {
      const { command, args, recoveryToken, rawJson, file } = request.args;
      if (command === 'fetch_drawing_asset' && rawJson)
        return database.fetch_file(args.noteId, args.id);
      // Match Tauri's JSON arguments: undefined object fields are omitted,
      // while null remains an explicit clear for partial note updates.
      const json = JSON.stringify({ command, args: jsonArgs(args) });
      const answer = file
        ? database.invoke_with_file(json, file)
        : database.invoke(json, recoveryToken);
      // Ahead of the answer: a sync that waited for this request sends it.
      if (database.changed()) worker.postMessage({ changed: true });
      return answer;
    }
    case 'receipt':
      return database.receipt(request.args.id) ?? null;
    case 'search':
      return search(request.id, request.args);
    case 'backup':
      return database.backup();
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
      cancelPendingUpgrade();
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
        // Release the importer Wasm instance and its linear memory after import finishes.
        importWasmPromise = undefined;
      }
    }
    case 'importCleanup':
      return database.import_cleanup(request.args.token);
    case 'notesDetect': {
      const { source } = request.args;
      const importer = await loadImportWasm();
      return importer.import_detect(
        new PickedFiles(source.files),
        source.name,
        source.single
      );
    }
    case 'notesImport': {
      const { source, options, receiptToken } = request.args;
      const importer = await loadImportWasm();
      closing = true;
      cancelPendingUpgrade();
      try {
        await settleRemoteCalls();
        if (!database) {
          throw {
            code: 'closed',
            message: 'Vault storage has not been opened'
          };
        }
        database.pause();
        let report: unknown;
        let importError: unknown;
        let hasImportError = false;
        try {
          report = await importer.import_notes(
            vaultNamespace(target).directory,
            vaultVfsName(),
            new PickedFiles(source.files),
            source.name,
            JSON.stringify(options),
            (progress) => worker.postMessage({ progress }),
            receiptToken
          );
          // Notify the page before awaiting the async OPFS reopen so Cancel
          // cannot misreport an already-committed import as rolled back.
          worker.postMessage({
            progress: {
              phase: 'committed',
              done: 0,
              total: 0,
              committed: report as ImportProgressMessage['committed']
            }
          });
        } catch (err) {
          importError = err;
          hasImportError = true;
        }
        try {
          await database.resume();
        } catch (resumeErr) {
          release();
          if (!hasImportError) throw resumeErr;
        }
        if (hasImportError) throw importError;
        // Keep the single-row import receipt on disk until the next import
        // overwrites it (or backup drops the table) so a Cancel handled before
        // the page processes this reply still sees the committed report.
        return report;
      } finally {
        closing = false;
        // Release the importer Wasm instance and its linear memory after import finishes.
        importWasmPromise = undefined;
      }
    }
    case 'notesImportReceipt':
      return database.take_import_receipt(request.args.token) ?? null;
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

/** Searches in short steps with the messages let in before each, so that a
 *  newer search ends this one. */
async function search(
  id: number,
  { query, filters }: Extract<StorageRequest, { method: 'search' }>['args']
) {
  const letMessagesIn = () => new Promise((resolve) => setTimeout(resolve));
  await letMessagesIn();
  if (id !== newestSearch || !database) return;
  database.search_start(query, JSON.stringify(filters));
  try {
    let over = false;
    while (!over) {
      await letMessagesIn();
      if (id !== newestSearch || !database) return;
      over = database.search_step((hits) =>
        worker.postMessage({ id, partial: hits })
      );
    }
  } finally {
    database?.search_end();
  }
}

/** Longer than an editor goes between two saves while someone types
 *  (`WAIT_LIMIT_MS` in ../editor/save-scheduler.ts). `QUIET` in
 *  src-tauri/src/search/mod.rs is the same. */
const QUIET_MS = 12_000;
let settleTimer: ReturnType<typeof setTimeout> | undefined;

/** After a request that may have changed a note: index it once nothing writes
 *  any more, so that the next search does not have to. */
function settleSearchLater() {
  if (scope !== 'vault' || !database) return;
  settleTimer ??= setTimeout(() => {
    queue = queue.then(() => {
      settleTimer = undefined;
      try {
        if (database?.settle_search()) settleSearchLater();
      } catch (error) {
        console.debug('[search] nothing indexed ahead of a search', error);
      }
    });
  }, QUIET_MS);
}

function release() {
  cancelPendingUpgrade();
  if (database) {
    try {
      database.pause();
    } catch {
      // Best-effort OPFS handle release before freeing the Wasm wrapper.
    }
    database.free();
  }
  database = undefined;
  syncEngineLoaded = false;
  ensuringSync = undefined;
  importWasmPromise = undefined;
  sessionRestoreNeeded = false;
  releaseOwnership?.();
  releaseOwnership = undefined;
}

// Initialization and every operation run in order, including concurrent
// callers. A remote request runs beside them once the vault is open.
let queue = Promise.resolve();
/** The last search asked for. Each keystroke asks for one and only the newest
 *  one's hits are shown, so the others stop or are not run. */
let newestSearch = 0;
worker.onmessage = (event) => {
  let remoteRequest: StorageRequest | undefined;
  try {
    const parsed = parseRequest(event.data);
    if (parsed.method === 'remote') remoteRequest = parsed;
    if (parsed.method === 'search') newestSearch = parsed.id;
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
        if (typeof result === 'object') {
          const { json, bytes } = result as FetchedFile;
          worker.postMessage({ id: request.id, ok: true, json, bytes }, [
            bytes.buffer
          ]);
        } else if (request.args.rawJson) {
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
        worker.postMessage(
          { id: request.id, ok: true, result },
          request.method === 'backup' ? [(result as Uint8Array).buffer] : []
        );
      }
    } catch (error) {
      worker.postMessage({ id, ok: false, error: storageError(error) });
    }
    settleSearchLater();
  });
};
