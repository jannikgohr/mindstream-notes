/**
 * The saved sign-in of a browser vault, kept for the next visit when the user
 * asked to be remembered. Runs in the storage worker.
 *
 * The app keeps the key to its saved session in the system's keyring. A
 * browser has none, so the key is sealed here with a WebCrypto key the
 * browser will not hand out (`extractable: false`), and that key is stored
 * beside it in IndexedDB. Reading the database's files gives neither the
 * session nor the key to open it. Clearing the site's data removes both.
 */

import type { VaultTarget } from './namespace';

const DATABASE = 'mindstream-sessions';
const STORE = 'sessions';

/** The key a vault's session is kept under: the vault's id, `default` for
 *  the first. A test vault's is apart from every real one. */
export function sessionVault(target: VaultTarget): string {
  return target.testId !== undefined
    ? `test:${target.testId}`
    : (target.vaultId ?? 'default');
}

/** What restores a session: the account, encrypted under `secret`. */
export interface SavedSession {
  username: string;
  serverUrl: string;
  blob: string;
  secret: string;
}

interface StoredSession {
  username: string;
  serverUrl: string;
  blob: string;
  iv: Uint8Array<ArrayBuffer>;
  sealed: ArrayBuffer;
  key: CryptoKey;
}

function open(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(DATABASE, 1);
    request.onupgradeneeded = () => request.result.createObjectStore(STORE);
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}

async function run<T>(
  mode: IDBTransactionMode,
  action: (store: IDBObjectStore) => IDBRequest<T>
): Promise<T> {
  const db = await open();
  try {
    return await new Promise<T>((resolve, reject) => {
      const transaction = db.transaction(STORE, mode);
      const request = action(transaction.objectStore(STORE));
      transaction.oncomplete = () => resolve(request.result);
      transaction.onerror = () => reject(transaction.error);
      transaction.onabort = () => reject(transaction.error);
    });
  } finally {
    db.close();
  }
}

/** Keep `session` for the vault `vault`, in place of any kept before. */
export async function rememberSession(
  vault: string,
  session: SavedSession
): Promise<void> {
  const key = await crypto.subtle.generateKey(
    { name: 'AES-GCM', length: 256 },
    false,
    ['encrypt', 'decrypt']
  );
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const sealed = await crypto.subtle.encrypt(
    { name: 'AES-GCM', iv },
    key,
    new TextEncoder().encode(session.secret)
  );
  const stored: StoredSession = {
    username: session.username,
    serverUrl: session.serverUrl,
    blob: session.blob,
    iv,
    sealed,
    key
  };
  await run('readwrite', (store) => store.put(stored, vault));
}

/** The session kept for `vault`, or null. One that no longer opens is
 *  dropped. */
export async function recallSession(
  vault: string
): Promise<SavedSession | null> {
  const stored = (await run('readonly', (store) => store.get(vault))) as
    | StoredSession
    | undefined;
  if (!stored) return null;
  try {
    const secret = await crypto.subtle.decrypt(
      { name: 'AES-GCM', iv: stored.iv },
      stored.key,
      stored.sealed
    );
    return {
      username: stored.username,
      serverUrl: stored.serverUrl,
      blob: stored.blob,
      secret: new TextDecoder().decode(secret)
    };
  } catch {
    await forgetSession(vault);
    return null;
  }
}

export async function forgetSession(vault: string): Promise<void> {
  await run('readwrite', (store) => store.delete(vault));
}
