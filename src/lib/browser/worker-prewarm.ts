/**
 * Zero-dependency storage worker prewarm used by `src/hooks.client.ts` so the
 * browser begins fetching/compiling `storage_bg.wasm` and opening the vault's
 * OPFS SQLite database at Wave 1, completely in parallel with SvelteKit route
 * resolution and main-thread JS loading.
 *
 * Only runs for normal persistent browser vaults (never test/demo vaults that
 * may carry a reset intent). Never touches OPFS or acquires the vault lock
 * without `INDEX_LOCK` validation matching `openListedVault` in `vault.ts`.
 */

import { BrowserStorageClient } from './client';
import { browserTestVaultId } from './testing';
import { vaultNamespace } from './namespace';
import { storageError } from './protocol';
import {
  browserPickerReason,
  browserTabVaultId,
  browserTabVaultListed,
  browserVaultsEnabled,
  browserVaultTarget,
  ENDED_WORKER_KEY,
  FIRST_VAULT_ID,
  INDEX_KEY,
  INDEX_LOCK,
  loseVaultBeforeOpen,
  readVaultIndex,
  setPrewarmedDefaultOpen,
  VAULT_URL_PARAM,
  writeVaultIndex,
  type PrewarmedDefaultStatus
} from './vaults';

export interface PrewarmedOpen {
  client: BrowserStorageClient;
  lockClient: string | undefined;
  vaultId: string;
}

interface PrewarmSession {
  cancelled: boolean;
  client?: BrowserStorageClient;
  onCancel?: () => void;
}

let prewarmedWorker: Worker | undefined;
let prewarmedOpen: Promise<PrewarmedOpen> | undefined;
let activeSession: PrewarmSession | undefined;
let ownershipReady: Promise<void> | undefined;
let resolveOwnershipReady: (() => void) | undefined;

function settleOwnership(): void {
  const resolve = resolveOwnershipReady;
  resolveOwnershipReady = undefined;
  resolve?.();
}

function rememberOpenedVaultUnderIndexLock(id: string): void {
  if (localStorage.getItem(INDEX_KEY) === null) return;
  const index = readVaultIndex();
  if (index.last !== id && index.vaults.some((vault) => vault.id === id)) {
    writeVaultIndex({ ...index, last: id });
  }
}

export function createStorageWorker(): Worker {
  return new Worker(new URL('./sqlite.worker.ts', import.meta.url), {
    type: 'module'
  });
}

export function takePrewarmedStorageWorker(): Worker | undefined {
  const worker = prewarmedWorker;
  prewarmedWorker = undefined;
  return worker;
}

/**
 * True on the common single-vault startup path: no multi-vault index in
 * localStorage, no `?vault=` URL parameter, and no recently ended worker
 * waiting out its lock release grace.
 *
 * In that case we validate under `INDEX_LOCK` that no multi-vault index was
 * created concurrently, pin this tab to the default vault, and post `open` to
 * the already-spawned worker. The worker acquires the vault's Web Lock with
 * `{ ifAvailable: true }`: if another tab owns it, the open fails with `busy`
 * without touching OPFS and `browserPickerReason()` falls back to the normal
 * grace/picker flow.
 */
function canOpenDefaultImmediately(): boolean {
  if (!browserVaultsEnabled() || !navigator.locks) return false;
  if (typeof localStorage === 'undefined' || typeof location === 'undefined')
    return false;
  if (localStorage.getItem(INDEX_KEY) !== null) return false;
  if (new URL(location.href).searchParams.get(VAULT_URL_PARAM) !== null)
    return false;
  try {
    if (sessionStorage.getItem(ENDED_WORKER_KEY) !== null) return false;
  } catch {
    return false;
  }
  return true;
}

/**
 * Spawn the storage worker immediately so it starts fetching and compiling
 * `storage_bg.wasm` at Wave 1, and for normal persistent vaults also kick off
 * the `open` handshake in parallel with SvelteKit boot.
 */
export function prewarmStorageWorker(): void {
  if (typeof Worker === 'undefined' || prewarmedWorker || prewarmedOpen) return;
  try {
    prewarmedWorker = createStorageWorker();
  } catch {
    prewarmedWorker = undefined;
    return;
  }
  // Test/demo vaults may carry a sessionStorage reset intent handled in vault.ts;
  // pre-spawn the worker for Wasm compilation only and let vault.ts open it.
  if (browserTestVaultId() !== undefined) return;

  const session: PrewarmSession = { cancelled: false };
  activeSession = session;

  if (canOpenDefaultImmediately()) {
    const namespace = vaultNamespace({});
    let resolveLock!: (status: PrewarmedDefaultStatus) => void;
    const lockStatusPromise = new Promise<PrewarmedDefaultStatus>((resolve) => {
      resolveLock = resolve;
    });
    session.onCancel = () => resolveLock('failed');
    setPrewarmedDefaultOpen(lockStatusPromise);

    const attempt: Promise<PrewarmedOpen> = (async () => {
      try {
        return await navigator.locks.request(INDEX_LOCK, async () => {
          if (session.cancelled) {
            resolveLock('failed');
            throw { code: 'cancelled', message: 'Prewarm discarded.' };
          }
          // Re-check under INDEX_LOCK: another tab could have created a named
          // vault and set it as `last` before we acquired the lock.
          if (localStorage.getItem(INDEX_KEY) !== null) {
            resolveLock('failed');
            throw { code: 'changed', message: 'Vault list changed.' };
          }
          // Pin this tab to the default vault while holding INDEX_LOCK so
          // settings, recovery, and openVault() agree on the same target.
          const pinnedId = browserTabVaultId();
          if (pinnedId !== FIRST_VAULT_ID) {
            resolveLock('failed');
            throw { code: 'changed', message: 'Tab resolved another vault.' };
          }
          const worker = takePrewarmedStorageWorker();
          if (!worker) {
            resolveLock('failed');
            throw { code: 'cancelled', message: 'Prewarm discarded.' };
          }
          const connection = new BrowserStorageClient(() => worker);
          session.client = connection;
          try {
            await connection.request(
              'open',
              { scope: 'vault', notifyLock: true },
              undefined,
              (partial) => {
                if (partial === 'lock-acquired' && !session.cancelled) {
                  resolveLock('opened');
                }
              }
            );
            if (session.cancelled) {
              connection.dispose();
              resolveLock('failed');
              throw { code: 'cancelled', message: 'Prewarm discarded.' };
            }
            resolveLock('opened');
            const lockClient = await navigator.locks.query().then(
              ({ held = [] }) =>
                held.find((lock) => lock.name === namespace.lock)?.clientId,
              () => undefined
            );
            if (session.cancelled) {
              connection.dispose();
              throw { code: 'cancelled', message: 'Prewarm discarded.' };
            }
            return { client: connection, lockClient, vaultId: pinnedId };
          } catch (error) {
            connection.dispose();
            const code =
              error && typeof error === 'object' && 'code' in error
                ? (error as { code?: unknown }).code
                : undefined;
            resolveLock(code === 'databaseBusy' ? 'busy' : 'failed');
            throw error;
          }
        });
      } catch (error) {
        resolveLock('failed');
        if (activeSession === session) {
          prewarmedOpen = undefined;
          activeSession = undefined;
        }
        throw error;
      }
    })();
    prewarmedOpen = attempt;
    void attempt.catch(() => {});
    return;
  }

  ownershipReady = new Promise<void>((resolve) => {
    resolveOwnershipReady = resolve;
  });
  const attempt: Promise<PrewarmedOpen> = (async (): Promise<PrewarmedOpen> => {
    try {
      const reason = await browserPickerReason();
      if (session.cancelled) {
        throw { code: 'cancelled', message: 'Prewarm discarded.' };
      }
      if (reason) {
        discardPrewarmedStorageWorker();
        throw { code: 'refused', message: 'This tab is choosing a vault' };
      }
      const id = browserTabVaultId();
      const target = browserVaultTarget();
      const namespace = vaultNamespace(target);
      const openInLock = async (): Promise<PrewarmedOpen> => {
        if (session.cancelled) {
          throw { code: 'cancelled', message: 'Prewarm discarded.' };
        }
        const worker = takePrewarmedStorageWorker();
        const connection = worker
          ? new BrowserStorageClient(() => worker)
          : new BrowserStorageClient();
        session.client = connection;
        try {
          await connection.request('open', {
            scope: 'vault',
            ...target
          });
          if (session.cancelled) {
            connection.dispose();
            throw { code: 'cancelled', message: 'Prewarm discarded.' };
          }
          if (browserVaultsEnabled() && navigator.locks) {
            // Only remember this vault as last-used after open succeeds and
            // while still holding INDEX_LOCK.
            try {
              rememberOpenedVaultUnderIndexLock(id);
            } catch (error) {
              console.warn('[vaults] could not remember the last vault', error);
            }
          }
          const lockClient = navigator.locks
            ? await navigator.locks.query().then(
                ({ held = [] }) =>
                  held.find((lock) => lock.name === namespace.lock)?.clientId,
                () => undefined
              )
            : undefined;
          if (session.cancelled) {
            connection.dispose();
            throw { code: 'cancelled', message: 'Prewarm discarded.' };
          }
          return { client: connection, lockClient, vaultId: id };
        } catch (error) {
          connection.dispose();
          if (!session.cancelled && storageError(error).code === 'databaseBusy')
            loseVaultBeforeOpen('otherTab');
          throw error;
        }
      };

      if (!browserVaultsEnabled() || !navigator.locks) {
        return await openInLock();
      }
      return await navigator.locks.request(INDEX_LOCK, async () => {
        if (session.cancelled) {
          throw { code: 'cancelled', message: 'Prewarm discarded.' };
        }
        if (!browserTabVaultListed()) {
          loseVaultBeforeOpen('missing');
          throw { code: 'notFound', message: 'This vault was deleted.' };
        }
        return await openInLock();
      });
    } catch (error) {
      if (activeSession === session) {
        prewarmedOpen = undefined;
        activeSession = undefined;
      }
      throw error;
    } finally {
      settleOwnership();
    }
  })();
  prewarmedOpen = attempt;
  // Suppress unhandled rejection if no caller adopts the prewarm (e.g. picker).
  void attempt.catch(() => {});
}

/**
 * Resolves once a multi-vault startup prewarm has opened its vault and recorded
 * itself as the last-used vault under `INDEX_LOCK`, or immediately when no
 * multi-vault prewarm is pending. If another tab got there first,
 * `browserPickerReason` has an answer from then on.
 */
export function waitForPrewarmedOwnership(): Promise<void> {
  return ownershipReady ?? Promise.resolve();
}

export function takePrewarmedOpen(): Promise<PrewarmedOpen> | undefined {
  const pending = prewarmedOpen;
  prewarmedOpen = undefined;
  activeSession = undefined;
  return pending;
}

export function discardPrewarmedStorageWorker(): void {
  setPrewarmedDefaultOpen(undefined);
  if (activeSession) {
    activeSession.cancelled = true;
    activeSession.onCancel?.();
    activeSession.client?.dispose();
    activeSession = undefined;
  }
  settleOwnership();
  ownershipReady = undefined;
  prewarmedWorker?.terminate();
  prewarmedWorker = undefined;
  const pending = prewarmedOpen;
  prewarmedOpen = undefined;
  if (pending) {
    void pending.then(
      ({ client }) => client.dispose(),
      () => {}
    );
  }
}
