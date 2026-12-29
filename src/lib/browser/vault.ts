import { BrowserStorageClient } from './client';
import {
  discardPrewarmedStorageWorker,
  takePrewarmedOpen,
  takePrewarmedStorageWorker
} from './worker-prewarm';
import {
  recoverBrowserNotes,
  rememberBrowserNote,
  beginBrowserWrite,
  clearBrowserTestRecovery
} from './recovery';
import type { BrowserCommand, BrowserRequest } from './commands';
import { emit } from '../api/events';
import type { UpdateNoteInput } from '../api/notes';
import type { SearchFilters } from '../api/search';
import { isBrowserDemo } from './demo';
import {
  askIfCarriedOverReload,
  askToPersistAfterReload,
  askToPersistAfterWrite
} from './storage-persistence.svelte';
import { browserTestVaultId } from './testing';
import { forgetTrashAgreement } from '$lib/trash/notice.svelte';
import { vaultNamespace } from './namespace';
import {
  browserPickerReason,
  browserTabVaultId,
  browserTabVaultListed,
  browserVaultsEnabled,
  browserVaultTarget,
  INDEX_LOCK,
  rememberBrowserVault,
  rememberEndedWorker
} from './vaults';
import {
  storageError,
  type BackupReply,
  type BrowserBackup,
  type ImportProgressMessage,
  type PickedSource,
  type StorageError
} from './protocol';
import { i18n, tUi, tUiFormat } from '$lib/settings/i18n.svelte';
import { commandWrites } from '$lib/storage/command-access';
import {
  canWriteStorage,
  markVaultLost,
  requireVaultAccess
} from '$lib/storage/vault-access.svelte';
import { whenNoImportRuns } from '$lib/storage/import-activity.svelte';
import { sessionHeldByTab } from './tab-session';
import { tTabOrWindow } from './installed';

// The healthy connection, if any. Set only after a successful open so a failed
// attempt never leaves a dead client cached.
let client: BrowserStorageClient | undefined;
// The in-flight open attempt, shared by concurrent callers so they all observe
// one outcome. Cleared when the attempt settles, success or failure.
let opening: Promise<BrowserStorageClient> | undefined;
let resetting = false;
let startupChecked = false;
let resetFailure: StorageError | undefined;
let firstOpenSettled: () => void;
const firstOpen = new Promise<void>((resolve) => {
  firstOpenSettled = resolve;
});
const notesImportAttempts = new Set<{
  cancelled: boolean;
  committed?: unknown;
}>();

let changeListener: (() => void) | undefined;
/** Hears of every change made in this tab that a sync has to send. */
export function onBrowserVaultChange(listener: () => void): void {
  changeListener = listener;
}

function failedReset(cause?: unknown): StorageError {
  const error = cause ? storageError(cause) : { code: 'refused' as const };
  return {
    ...error,
    message:
      tUi(isBrowserDemo() ? 'browser.demo.failed' : 'browser.testing.blocked') +
      ('message' in error ? ` ${error.message}` : '')
  };
}

/**
 * A terminated worker gives up the vault lock a moment after `terminate()`
 * returns, and opening before that would report another tab. The limit keeps
 * a real second tab from blocking this forever: the open then refuses as usual.
 */
async function waitForTerminatedWorker(lock: string): Promise<void> {
  try {
    await navigator.locks?.request(
      lock,
      { signal: AbortSignal.timeout(WORKER_RELEASE_TIMEOUT_MS) },
      () => {}
    );
  } catch (error) {
    if (!(error instanceof DOMException && error.name === 'TimeoutError'))
      throw error;
  }
}

/**
 * Another tab owns the vault. Queue for its lock and reload once it is free,
 * so every store loads from the start. Chrome won't freeze an owner while a
 * queued request waits on its lock.
 */
let queuedForVault = false;
function reloadWhenVaultFree(lock: string): void {
  if (queuedForVault || !navigator.locks) return;
  queuedForVault = true;
  void navigator.locks.request(lock, () => location.reload());
}

/**
 * Open while holding the vault list's lock, so a vault another tab deletes
 * meanwhile is not created again: deletion takes the same lock first. Says
 * which Web Locks client holds the vault: every open takes the list's lock,
 * so it is this tab's worker.
 */
async function openListedVault(
  connection: BrowserStorageClient,
  vaultLock: string
): Promise<string | undefined> {
  const target = browserVaultTarget();
  const open = () =>
    connection.request('open', {
      scope: 'vault',
      ...target,
      ...(target.testId ? { language: i18n.language } : {})
    });
  // Without Web Locks the worker refuses as `unsupported`, which the app
  // shows as such.
  if (!browserVaultsEnabled() || !navigator.locks) {
    await open();
    return undefined;
  }
  let deleted = false;
  const holder = await navigator.locks.request(INDEX_LOCK, async () => {
    if (!browserTabVaultListed()) {
      deleted = true;
      return undefined;
    }
    await open();
    return navigator.locks.query().then(
      ({ held = [] }) => held.find((lock) => lock.name === vaultLock)?.clientId,
      () => undefined
    );
  });
  if (!deleted) return holder;
  // Another tab deleted it since this page loaded. A fresh page asks which
  // vault to open instead.
  location.reload();
  return new Promise<never>(() => {});
}

let watchingFocus = false;
/** A new tab opens the vault of the tab used last. */
function rememberLastVault(): void {
  const remember = () =>
    rememberBrowserVault().catch((error: unknown) =>
      console.warn('[vaults] could not remember the last vault', error)
    );
  void remember();
  if (watchingFocus || !browserVaultsEnabled()) return;
  watchingFocus = true;
  window.addEventListener('focus', () => {
    if (client && !client.isClosed) void remember();
  });
}

/** A tab that shows the vault picker opens no vault, whatever asks for one. */
async function refuseInPicker(): Promise<void> {
  if (!(await browserPickerReason())) return;
  discardPrewarmedStorageWorker();
  throw { code: 'refused', message: 'This tab is choosing a vault' };
}

async function openVault(): Promise<BrowserStorageClient> {
  const testId = browserTestVaultId();
  const namespace = vaultNamespace(browserVaultTarget());
  const resetKey = namespace.reset;
  let reset = false;
  // Read reset intent once, before the first open. Consume it before spawning
  // the worker: a crash or refusal must never leave an automatic future wipe.
  if (!startupChecked) {
    startupChecked = true;
    if (testId && resetKey) {
      try {
        const intent = sessionStorage.getItem(resetKey);
        if (intent === '1') {
          sessionStorage.setItem(resetKey, 'failed');
          reset = true;
        } else if (intent !== null) {
          resetFailure = failedReset();
        }
      } catch (cause) {
        resetFailure = failedReset(cause);
      }
    }
  }
  if (resetFailure) throw resetFailure;
  await refuseInPicker();
  if (client?.isClosed) await waitForTerminatedWorker(namespace.lock);
  let connection: BrowserStorageClient | undefined;
  let lockClient: string | undefined;
  try {
    const prewarmed = !reset ? takePrewarmedOpen() : undefined;
    const prewarmedResult = prewarmed
      ? await prewarmed.catch(() => undefined)
      : undefined;
    if (prewarmedResult && prewarmedResult.vaultId === browserTabVaultId()) {
      connection = prewarmedResult.client;
      lockClient = prewarmedResult.lockClient;
      const opened = connection;
      opened.onClose = () => {
        if (client === opened) markVaultLost();
        if (lockClient) rememberEndedWorker(namespace.lock, lockClient);
      };
      if (connection.isClosed && lockClient)
        rememberEndedWorker(namespace.lock, lockClient);
      await recoverBrowserNotes(connection);
    } else {
      prewarmedResult?.client.dispose();
      // It may have failed because another tab took the vault.
      if (prewarmed) await refuseInPicker();
      // Constructor failures participate in the same startup reset gate.
      const prewarmedWorker = takePrewarmedStorageWorker();
      connection = prewarmedWorker
        ? new BrowserStorageClient(() => prewarmedWorker)
        : new BrowserStorageClient();
      // The vault lock goes with the worker, and another tab may take it at
      // once. Writes from this window wait from then on, not from its next
      // call. A reload after the worker ends waits for its lock
      // (`browserPickerReason`).
      const opened = connection;
      opened.onClose = () => {
        if (client === opened) markVaultLost();
        if (lockClient) rememberEndedWorker(namespace.lock, lockClient);
      };
      if (reset && testId && resetKey) {
        await connection.request('resetTestVault', {
          testId,
          language: i18n.language
        });
        clearBrowserTestRecovery(testId);
        sessionStorage.removeItem(resetKey);
        if (isBrowserDemo()) {
          // Only now is the reset sure to have happened. This page may already
          // hold the old settings, so forget them and load once more. Writes
          // wait for the vault, which this page never opens.
          // eslint-disable-next-line no-restricted-properties
          for (const key of DEMO_STATE_KEYS) localStorage.removeItem(key);
          location.reload();
          return new Promise<never>(() => {});
        }
      } else {
        lockClient = await openListedVault(connection, namespace.lock);
        if (connection.isClosed && lockClient)
          rememberEndedWorker(namespace.lock, lockClient);
        await recoverBrowserNotes(connection);
      }
    }
  } catch (error) {
    connection?.dispose();
    if (reset) {
      resetFailure = failedReset(error);
      throw resetFailure;
    }
    const failure = storageError(error);
    if (failure.code === 'databaseBusy') {
      reloadWhenVaultFree(namespace.lock);
      throw {
        ...failure,
        message: tTabOrWindow('browser.vaultBusy', 'browser.vaultBusy.window')
      };
    }
    throw error;
  }
  client = connection;
  connection.onChange = () => changeListener?.();
  connection.onPulled = (settled) => void emit('tree-pulled', settled);
  rememberLastVault();
  askIfCarriedOverReload();
  return connection;
}

function connect(): Promise<BrowserStorageClient> {
  if (resetFailure) return Promise.reject(resetFailure);
  if (resetting)
    return Promise.reject({
      code: 'closed',
      message: 'The test vault is being reset'
    });
  // A client whose worker was terminated is replaced here, on the next call,
  // rather than being retried inside the failed call.
  if (client && !client.isClosed) return Promise.resolve(client);
  // The worker stopped: whatever this window loaded may be stale, and the
  // lock may now belong to another tab. Writes wait for a fresh load.
  if (client?.isClosed) markVaultLost();
  if (!opening) {
    const replacing = client?.isClosed && sessionHeldByTab();
    opening = openVault().finally(() => {
      opening = undefined;
      firstOpenSettled();
    });
    // The session this tab held ended with the old worker.
    if (replacing)
      void opening.then(
        () =>
          import('$lib/api/auth.svelte').then((auth) =>
            auth.refreshAuthSession()
          ),
        () => {}
      );
  }
  return opening;
}

/** Settles once this page's first attempt to open its vault has ended, opened
 * or not, so the storage engine is no longer downloading. */
export function browserVaultOpenSettled(): Promise<void> {
  return firstOpen;
}

/** No storage request is waiting for the worker and no backup is being made, so
 * a reload cuts none short. */
export function browserStorageIdle(): boolean {
  return !opening && !client?.busy && !backupsUnderWay;
}

/** A large vault takes minutes to snapshot and compress. A stalled worker is
 * still caught, but this must not look like one. */
const BACKUP_TIMEOUT_MS = 10 * 60_000;

/** A worker stopped partway through a large write took 2 seconds to let go on
 * a busy machine. This only delays the refusal when another tab really has
 * taken the vault, and a free lock doesn't wait at all. */
const WORKER_RELEASE_TIMEOUT_MS = 15_000;

/** A notes import runs for as long as the vault needs, and the user can stop
 * it. This only catches a worker that stopped answering altogether. */
const NOTES_IMPORT_TIMEOUT_MS = 6 * 60 * 60_000;

let backupsUnderWay = 0;
/** Settles with nothing, so that it does not keep the archive. */
let lastBackup: Promise<void> = Promise.resolve();

/** Only the copy holds the storage worker. A second backup, such as the one a
 * restore makes first, waits for the first, because each needs a few times the
 * vault's size in memory. */
export async function backupBrowserVault(): Promise<BrowserBackup> {
  backupsUnderWay += 1;
  const before = lastBackup;
  const backup = (async () => {
    await before;
    const connection = await connect();
    return makeBackup(
      await connection.request('backup', undefined, BACKUP_TIMEOUT_MS)
    );
  })();
  lastBackup = backup.then(
    () => {},
    () => {}
  );
  try {
    return await backup;
  } finally {
    backupsUnderWay -= 1;
  }
}

/** The worker's memory goes with it, whatever way it ends. */
async function makeBackup(vault: Uint8Array): Promise<BrowserBackup> {
  const worker = new Worker(new URL('./backup.worker.ts', import.meta.url), {
    type: 'module'
  });
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    const reply = await new Promise<BackupReply>((resolve, reject) => {
      const fail = (message: string) =>
        reject({ code: 'worker', message } satisfies StorageError);
      worker.onmessage = (event: MessageEvent<BackupReply>) =>
        resolve(event.data);
      worker.onerror = (event) =>
        fail(event.message || 'The backup could not be made');
      worker.onmessageerror = () => fail('The backup could not be read');
      timer = setTimeout(
        () => fail('The backup took too long'),
        BACKUP_TIMEOUT_MS
      );
      worker.postMessage(vault, [vault.buffer]);
    });
    if (!reply.ok) throw reply.error;
    return reply.backup;
  } finally {
    clearTimeout(timer);
    worker.terminate();
  }
}

export async function stageBrowserBackup(archive: Blob): Promise<unknown> {
  await requireVaultAccess('staging a backup');
  const connection = await connect();
  return connection.request('importBegin', { archive }, BACKUP_TIMEOUT_MS);
}

export async function mergeBrowserBackup(token: string): Promise<unknown> {
  await requireVaultAccess('merging a backup');
  forgetTrashAgreement();
  const connection = await connect();
  const merged = await connection.request(
    'importMerge',
    { token },
    BACKUP_TIMEOUT_MS
  );
  askToPersistAfterWrite();
  return merged;
}

/** Replaces the vault and closes it, so the page must reload afterwards. */
export async function restoreBrowserBackup(
  token: string,
  sameAccount: boolean
): Promise<boolean> {
  await requireVaultAccess('restoring a backup');
  forgetTrashAgreement();
  const connection = await connect();
  const restored = await connection.request(
    'importRestore',
    { token, sameAccount },
    BACKUP_TIMEOUT_MS
  );
  askToPersistAfterReload();
  return restored;
}

export async function discardBrowserBackup(token: string): Promise<void> {
  await requireVaultAccess('discarding a staged backup');
  const connection = await connect();
  await connection.request('importCleanup', { token });
}

/** Each batch of hits goes to `onHits` as the worker builds it. */
export async function searchBrowserNotes(
  query: string,
  filters: SearchFilters,
  onHits: (hits: unknown) => void
): Promise<void> {
  const connection = await connect();
  await connection.request('search', { query, filters }, undefined, onHits);
}

export async function detectBrowserNotes(
  source: PickedSource
): Promise<unknown> {
  const connection = await connect();
  return connection.request('notesDetect', { source });
}

export async function importBrowserNotes(
  source: PickedSource,
  options: Record<string, unknown>,
  onProgress: (progress: ImportProgressMessage) => void
): Promise<unknown> {
  const attempt: { cancelled: boolean; committed?: unknown } = {
    cancelled: false
  };
  notesImportAttempts.add(attempt);
  let connection: BrowserStorageClient | undefined;
  let started = false;
  const receiptToken = crypto.randomUUID();
  const handleProgress = (progress: ImportProgressMessage) => {
    if (progress.phase === 'committed' && progress.committed !== undefined) {
      attempt.committed = progress.committed;
    }
    onProgress?.(progress);
  };
  try {
    await requireVaultAccess('importing notes');
    connection = await connect();
    if (attempt.cancelled) throw { code: 'closed' };
    connection.onProgress = handleProgress;
    started = true;
    const imported = await connection.request(
      'notesImport',
      { source, options, receiptToken },
      NOTES_IMPORT_TIMEOUT_MS
    );
    askToPersistAfterWrite();
    return imported;
  } catch (error) {
    // Once the importer committed to OPFS, neither a post-commit reopen failure
    // nor a Cancel click handled before the `committed` progress arrived may
    // treat the saved notes as rolled back.
    if (attempt.committed !== undefined) {
      askToPersistAfterWrite();
      return attempt.committed;
    }
    if (
      started &&
      (attempt.cancelled ||
        connection?.isClosed ||
        storageError(error).code === 'closed')
    ) {
      const reconnected = await connect().catch(() => undefined);
      const committed = reconnected
        ? await reconnected
            .request('notesImportReceipt', { token: receiptToken })
            .catch(() => null)
        : null;
      if (committed !== null && committed !== undefined) {
        attempt.committed = committed;
        askToPersistAfterWrite();
        return committed;
      }
    }
    throw error;
  } finally {
    notesImportAttempts.delete(attempt);
    if (connection?.onProgress === handleProgress)
      connection.onProgress = undefined;
  }
}

/** A busy worker can't read a cancel message, so stop it. The import is one
 * transaction, so the next call reconnects and the vault's open rolls all of it
 * back. Once the worker reports `committed`, stopping is a no-op. */
export function cancelBrowserNotesImport(): void {
  let cancellable = false;
  for (const attempt of notesImportAttempts) {
    if (attempt.committed !== undefined) continue;
    attempt.cancelled = true;
    cancellable = true;
  }
  if (!cancellable) return;
  client?.dispose();
}

/** SQLite stores a row of up to 1,000,000,000 bytes, and a file shares its row
 * with its id, type and hash. */
const MAX_FILE_MB = 999;

export async function invokeBrowser(
  command: BrowserCommand,
  args: Record<string, unknown> = {},
  file?: Blob
): Promise<unknown> {
  if (file && file.size > MAX_FILE_MB * 1_000_000)
    throw {
      code: 'refused',
      message: tUiFormat('browser.fileTooLarge', { limit: MAX_FILE_MB })
    };
  // These two are browser-only, so they have no entry in the shared command
  // table.
  const writes =
    command === 'insert_demo_notes' ||
    (command !== 'render_markdown_state' && commandWrites(command, args));
  if (writes) {
    await requireVaultAccess(command);
    // The import is one transaction in the worker; a write would only queue
    // behind it there.
    await whenNoImportRuns();
  }
  let connection = await connect();
  // Reconnecting after the worker stopped returns the window to pending: the
  // tree it loaded may be stale, and another tab may have owned the vault
  // meanwhile. The write waits for the reload like any other.
  if (writes && !canWriteStorage()) {
    await requireVaultAccess(command);
    connection = await connect();
  }
  // The IPC adapter retains its existing validators. Rust deserializes this
  // request into VaultRequest before any query or mutation can execute.
  const { recoveryToken, ...operationArgs } = args;
  const writeId =
    command === 'save_note'
      ? (args.input as { id?: string } | undefined)?.id
      : command === 'drawing_save_ink_state'
        ? (args.noteId as string)
        : undefined;
  const write =
    writeId && typeof recoveryToken === 'string'
      ? beginBrowserWrite(writeId, recoveryToken)
      : { finish: () => {}, token: undefined };
  try {
    const result = await connection.request('invoke', {
      command,
      args: operationArgs,
      ...(write.token ? { recoveryToken: write.token } : {}),
      ...(file ? { file } : {})
    } as BrowserRequest & { recoveryToken?: string; file?: Blob });
    rememberBrowserNote(
      result,
      command === 'save_note'
        ? (args.input as UpdateNoteInput).yrs_state
        : undefined
    );
    // Startup hands the trash setting over, which gives the vault nothing to
    // lose.
    if (writes && command !== 'settle_trash_retention')
      askToPersistAfterWrite();
    if (command === 'drawing_save_ink_state') {
      // The native-compatible ink command returns void. Read its merged state so
      // a concurrent pending checkpoint can be based on the acknowledged content.
      rememberBrowserNote(
        await connection.request('invoke', {
          command: 'load_note',
          args: { id: args.noteId as string }
        })
      );
    }
    return result;
  } finally {
    write.finish();
  }
}

/** Long enough for a first sync of a large vault. */
const REMOTE_TIMEOUT_MS = 30 * 60_000;
/** The remote requests that write to the vault. */
const REMOTE_WRITES = new Set([
  'sync',
  'logout',
  'accept_share',
  'leave_shared_collection',
  'stop_sharing_synced',
  'invite_collection',
  'create_share_link'
]);

/**
 * A request for the server that hosts this page, run by the storage worker
 * beside its queue. See `src-tauri/browser-wasm/src/remote.rs`.
 */
export async function invokeRemote(
  command: string,
  args?: Record<string, unknown>,
  options: { remember?: boolean } = {}
): Promise<unknown> {
  if (REMOTE_WRITES.has(command)) await requireVaultAccess(command);
  const connection = await connect();
  return connection.request(
    'remote',
    {
      command,
      ...(args ? { args } : {}),
      ...(options.remember !== undefined ? { remember: options.remember } : {})
    },
    REMOTE_TIMEOUT_MS
  );
}

/** Request one test-only reset attempt before the next page opens storage.
 * Closing first prevents old editors from reopening storage during navigation. The fresh
 * worker acquires the test lock before deletion, reseeding, and journal cleanup. */
/**
 * What the demo's Reset clears besides the vault directory, which takes the
 * notes, attachments and plugin storage with it: the vault's settings, its
 * layout and its plugin switches. The demo opens the first vault's keys.
 */
const DEMO_STATE_KEYS = [
  'notes-app:settings:v1:vault:default',
  'notes-app:preferences:v1',
  'notes-app:dock-layout:v1',
  'notes-app:dock-layout:v1:vault:default',
  'notes-app:browser-plugins-enabled:v1',
  'notes-app:trash-notice:v1:vault:default'
];

export async function prepareBrowserTestReset(): Promise<void> {
  const id = browserTestVaultId();
  if (!id)
    throw new Error(
      'Reset is available only for an isolated browser test vault'
    );
  const key = vaultNamespace(id).reset!;
  sessionStorage.setItem(key, '1');
  resetting = true;
  const connection = client ?? (await opening?.catch(() => undefined));
  try {
    await connection?.close();
  } catch {
    // Reset intentionally discards this test vault. A failed close still
    // terminates its worker, and the new owner must obtain the lock to delete.
  } finally {
    connection?.dispose();
    discardPrewarmedStorageWorker();
    client = undefined;
    opening = undefined;
  }
}

if (import.meta.hot) {
  import.meta.hot.dispose(() => {
    client?.dispose();
    discardPrewarmedStorageWorker();
    client = undefined;
    opening = undefined;
  });
}
