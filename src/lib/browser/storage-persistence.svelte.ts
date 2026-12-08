import { isBrowserDemo } from './demo';

/**
 * Whether the browser may evict this origin's data, vault included, when
 * space runs low. `persist()` asks to keep it: Chrome and Safari decide by
 * themselves, from engagement and whether the app is installed, and Firefox
 * asks the user.
 */
export const storagePersistence = $state<{
  state: 'unknown' | 'persistent' | 'temporary' | 'unsupported';
  usage?: number;
  quota?: number;
}>({ state: 'unknown' });

export async function refreshStoragePersistence(): Promise<void> {
  const storage = navigator.storage;
  if (!storage?.persisted) {
    storagePersistence.state = 'unsupported';
    return;
  }
  try {
    storagePersistence.state = (await storage.persisted())
      ? 'persistent'
      : 'temporary';
    const estimate = await storage.estimate?.();
    storagePersistence.usage = estimate?.usage;
    storagePersistence.quota = estimate?.quota;
  } catch {
    storagePersistence.state = 'unsupported';
  }
}

export async function requestStoragePersistence(): Promise<void> {
  try {
    if (!(await navigator.storage?.persisted?.()))
      await navigator.storage?.persist?.();
  } catch {
    /* Shown as not kept. */
  }
  await refreshStoragePersistence();
}

let asked = false;
const AFTER_RELOAD = 'mindstream:storage-persistence:ask-after-reload';

/** Asks once per page load, when the first write gives the vault something to
 * lose. The demo doesn't ask: its notes are samples it can reset. */
export function askToPersistAfterWrite(): void {
  if (asked || isBrowserDemo()) return;
  asked = true;
  void requestStoragePersistence();
}

/** A restore reloads the page at once, which can cancel Firefox's prompt.
 * The page the reload opens asks instead, once its vault is open. */
export function askToPersistAfterReload(): void {
  try {
    sessionStorage.setItem(AFTER_RELOAD, '1');
  } catch {
    /* The next write asks. */
  }
}

export function askIfCarriedOverReload(): void {
  try {
    if (sessionStorage.getItem(AFTER_RELOAD) === null) return;
    sessionStorage.removeItem(AFTER_RELOAD);
  } catch {
    return;
  }
  askToPersistAfterWrite();
}
