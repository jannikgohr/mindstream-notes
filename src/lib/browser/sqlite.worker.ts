import { packBackup, unpackBackup, type BackupParts } from './backup-archive';
import {
  forgetSession,
  recallSession,
  rememberSession,
  sessionVault
} from './credentials';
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
  invoke(request: unknown, recoveryToken?: string): unknown;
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
  old_vault_pending(): boolean;
  import_old_vault(): unknown;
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
  default(options: { module_or_path: string }): Promise<unknown>;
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
/** Remote calls under way. Closing the vault waits for them. */
const remoteCalls = new Set<Promise<unknown>>();
/** The vault is closing: remote calls already running end, new ones are
 *  refused. */
let closing = false;

/** Whose saved sign-in this worker keeps: one per vault, see
 *  `forgetVaultState`. */
function vaultId() {
  return sessionVault(target);
}

async function open(reset = false) {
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
    // The build id lets the service worker answer with this build's engine
    // after a newer version has taken over.
    const file = (name: string) =>
      new URL(
        `${import.meta.env.BASE_URL.replace(/\/$/, '')}/browser-wasm/${name}?v=${import.meta.env.VITE_APP_BUILD}`,
        self.location.origin
      ).href;
    const wasm = (await import(
      /* @vite-ignore */ file('storage.js')
    )) as WasmModule;
    await wasm.default({ module_or_path: file('storage_bg.wasm') });
    wasm.set_device_name(browserDeviceName(worker.navigator.userAgent));
    database = await (scope !== 'vault'
      ? wasm.BrowserDatabase.open()
      : target.testId
        ? wasm.BrowserDatabase.open_test_vault(target.testId, language)
        : target.vaultId
          ? wasm.BrowserDatabase.open_named_vault(target.vaultId)
          : wasm.BrowserDatabase.open_vault());
    if (scope === 'vault') await restoreSession(database);
  } catch (error) {
    releaseOwnership?.();
    releaseOwnership = undefined;
    throw error;
  }
}

/** Sign back in with the session this vault kept, if it kept one. */
async function restoreSession(opened: WasmDatabase) {
  let saved;
  try {
    saved = await recallSession(vaultId());
  } catch (error) {
    console.warn('[auth] the saved sign-in could not be read', error);
    return;
  }
  if (!saved) return;
  try {
    await opened.remote({ command: 'restore', args: saved });
  } catch (error) {
    console.warn('[auth] the saved sign-in does not open any more', error);
    await forgetSaved();
  }
}

/** Drop the saved sign-in. A browser that cannot was unable to save one
 *  either, so the session still ends. */
async function forgetSaved() {
  try {
    await forgetSession(vaultId());
  } catch (error) {
    console.warn('[auth] the saved sign-in could not be removed', error);
  }
}

/** A request for the sync server, with the saved sign-in kept or dropped as
 *  its outcome says. The session's key never leaves the worker. */
async function remote(args: RemoteArgs): Promise<unknown> {
  if (!database || scope !== 'vault' || closing)
    throw { code: 'closed', message: 'Vault storage has not been opened' };
  const { command, remember } = args;
  // Signing out here comes first; telling the server is best effort.
  if (command === 'logout') await forgetSaved();
  const result = await database.remote(
    args.args ? { command, args: args.args } : { command }
  );
  if (command === 'login' || command === 'signup' || command === 'recover') {
    const opened = result as {
      session: { username: string; server_url: string };
      saved: { blob: string; secret: string };
      recovery_key?: string;
    };
    let remembered = false;
    try {
      if (remember) {
        await rememberSession(vaultId(), {
          username: opened.session.username,
          serverUrl: opened.session.server_url,
          ...opened.saved
        });
        remembered = true;
      } else {
        await forgetSession(vaultId());
      }
    } catch (error) {
      // The session holds in this tab, and a new recovery key must reach
      // the user whatever happened here.
      console.warn('[auth] the sign-in could not be saved', error);
    }
    return {
      session: opened.session,
      recovery_key: opened.recovery_key,
      remembered
    };
  }
  if (
    command === 'sync' &&
    (result as { outcome?: string } | null)?.outcome === 'sessionEnded'
  )
    await forgetSaved();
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
  await open();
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
    case 'oldVaultPending':
      return database.old_vault_pending();
    case 'importOldVault':
      return database.import_old_vault();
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
      worker.postMessage({ id: request.id, ok: true, result });
    } catch (error) {
      worker.postMessage({ id, ok: false, error: storageError(error) });
    }
  });
};
