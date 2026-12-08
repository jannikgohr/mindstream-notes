/**
 * The browser's vault list, kept in localStorage for the whole origin, and the
 * vault this tab opens.
 *
 * A tab names its vault in the URL (`?vault=<id>`), so a reload or a bookmark
 * keeps it. Without one it opens the vault a tab last opened or focused. Each
 * vault has its own Web Lock, so different tabs can own different vaults.
 */
import type { Profile } from '$lib/api/profiles';
import { isRecord } from '$lib/validation';
import { browserStorageEnabled } from './commands';
import { isTestVaultId, vaultNamespace, type VaultTarget } from './namespace';
import { browserTestVaultId } from './testing';

/** The vault from before there could be several, with its storage unmoved.
 * Settings and layout already used this ID for it. */
export const FIRST_VAULT_ID = 'default';
export const VAULT_URL_PARAM = 'vault';
export const INDEX_KEY = 'mindstream:browser-vaults:v1';
export const INDEX_LOCK = 'mindstream:browser-vaults:index';

export interface BrowserVaultIndex {
  /** The vault a tab without `?vault=` opens. */
  last: string;
  vaults: Profile[];
}

/** A normal persistent build. QA and the demo keep their one isolated vault. */
export function browserVaultsEnabled(): boolean {
  return (
    typeof window !== 'undefined' &&
    !('__TAURI_INTERNALS__' in window) &&
    browserStorageEnabled() &&
    browserTestVaultId() === undefined
  );
}

function parseVault(value: unknown): Profile {
  if (
    !isRecord(value) ||
    !isTestVaultId(value.id) ||
    typeof value.name !== 'string' ||
    !value.name.trim() ||
    typeof value.created_at !== 'string' ||
    (value.color !== undefined && typeof value.color !== 'string')
  )
    throw new Error('The browser vault list is damaged');
  return {
    id: value.id,
    name: value.name,
    created_at: value.created_at,
    ...(value.color === undefined ? {} : { color: value.color })
  };
}

export function parseVaultIndex(raw: string): BrowserVaultIndex {
  const value: unknown = JSON.parse(raw);
  if (!isRecord(value) || !Array.isArray(value.vaults))
    throw new Error('The browser vault list is damaged');
  const vaults = value.vaults.map(parseVault);
  const ids = new Set(vaults.map((vault) => vault.id));
  if (
    vaults.length === 0 ||
    ids.size !== vaults.length ||
    typeof value.last !== 'string' ||
    !ids.has(value.last)
  )
    throw new Error('The browser vault list is damaged');
  return { last: value.last, vaults };
}

/** Throws on a damaged list, which nothing may then save over. */
export function readVaultIndex(): BrowserVaultIndex {
  const raw = localStorage.getItem(INDEX_KEY);
  if (raw === null)
    return {
      last: FIRST_VAULT_ID,
      vaults: [{ id: FIRST_VAULT_ID, name: 'Default', created_at: '' }]
    };
  return parseVaultIndex(raw);
}

export function writeVaultIndex(index: BrowserVaultIndex): void {
  localStorage.setItem(INDEX_KEY, JSON.stringify(index));
}

let tabVault: string | undefined;

/** The vault this tab opened. It does not change until the page loads again. */
export function browserTabVaultId(): string {
  if (tabVault) return tabVault;
  if (!browserVaultsEnabled()) return FIRST_VAULT_ID;
  let index: BrowserVaultIndex;
  try {
    index = readVaultIndex();
  } catch (error) {
    // The URL's vault can't be checked against the list, and opening an
    // unlisted one would create it.
    console.error('[vaults] opening the first vault', error);
    return (tabVault = FIRST_VAULT_ID);
  }
  const listed = (id: string | null) =>
    id !== null && index.vaults.some((vault) => vault.id === id);
  const requested = new URL(location.href).searchParams.get(VAULT_URL_PARAM);
  tabVault = listed(requested) ? requested! : index.last;
  return tabVault;
}

export function browserVaultListed(id: string): boolean {
  try {
    return readVaultIndex().vaults.some((vault) => vault.id === id);
  } catch {
    // A damaged list sends tabs to the first vault, which stays usable.
    return id === FIRST_VAULT_ID;
  }
}

/** False once another tab deleted this tab's vault. */
export function browserTabVaultListed(): boolean {
  return browserVaultListed(browserTabVaultId());
}

/** Where this tab's storage lives. */
export function browserVaultTarget(): VaultTarget {
  const testId = browserTestVaultId();
  if (testId !== undefined) return { testId };
  const vaultId = browserTabVaultId();
  return vaultId === FIRST_VAULT_ID ? {} : { vaultId };
}

export function browserRecoveryNamespace() {
  return vaultNamespace(browserVaultTarget());
}

export function browserVaultUrl(id: string): string {
  const url = new URL(location.href);
  url.searchParams.set(VAULT_URL_PARAM, id);
  url.hash = '';
  return url.href;
}

/** Run a read-modify-write of the list while no other tab changes it. */
export async function withVaultIndex<T>(
  change: (index: BrowserVaultIndex) => T | Promise<T>
): Promise<T> {
  return await navigator.locks.request(INDEX_LOCK, () =>
    change(readVaultIndex())
  );
}

/** New tabs without `?vault=` open this tab's vault from now on. */
export async function rememberBrowserVault(): Promise<void> {
  if (!browserVaultsEnabled()) return;
  const id = browserTabVaultId();
  await withVaultIndex((index) => {
    if (index.last === id || !index.vaults.some((vault) => vault.id === id))
      return;
    writeVaultIndex({ ...index, last: id });
  });
}

/** For tests: forget the vault this module resolved. */
export function resetBrowserTabVault(): void {
  tabVault = undefined;
}
