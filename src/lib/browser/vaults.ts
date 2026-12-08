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

export async function heldLocks(): Promise<Set<string>> {
  const { held = [] } = await navigator.locks.query();
  return new Set(held.map((lock) => lock.name ?? ''));
}

export type BrowserPickerReason =
  | { kind: 'missing' }
  | { kind: 'otherTab'; id: string };

/** The page before a reload stops its worker, which lets go of the vault a
 * moment later. Only a real owner makes the picker wait this long. */
const RELEASE_GRACE_MS = 1500;

async function vaultFree(lock: string): Promise<boolean> {
  if (!(await heldLocks()).has(lock)) return true;
  try {
    await navigator.locks.request(
      lock,
      { signal: AbortSignal.timeout(RELEASE_GRACE_MS) },
      () => {}
    );
    return true;
  } catch (error) {
    if (error instanceof DOMException && error.name === 'TimeoutError')
      return false;
    throw error;
  }
}

async function checkPickerReason(): Promise<BrowserPickerReason | undefined> {
  let index: BrowserVaultIndex;
  try {
    index = readVaultIndex();
  } catch {
    // A damaged list opens the first vault, which reports it.
    return undefined;
  }
  const requested = new URL(location.href).searchParams.get(VAULT_URL_PARAM);
  if (requested !== null && !index.vaults.some((v) => v.id === requested))
    return { kind: 'missing' };
  const id = browserTabVaultId();
  const lock = vaultNamespace(
    id === FIRST_VAULT_ID ? {} : { vaultId: id }
  ).lock;
  return (await vaultFree(lock)) ? undefined : { kind: 'otherTab', id };
}

let pickerReason: Promise<BrowserPickerReason | undefined> | undefined;

/**
 * Why this tab shows the vault picker instead of the app, if it does. Native
 * shows it when the vault used last can't be opened; a tab can't open a vault
 * another tab owns, nor one its URL names that no longer exists. Decided once
 * per page load: the storage connection asks too, since modules the page
 * imports may reach for the vault before the layout has decided.
 */
export function browserPickerReason(): Promise<
  BrowserPickerReason | undefined
> {
  if (!browserVaultsEnabled()) return Promise.resolve(undefined);
  pickerReason ??= checkPickerReason().catch((error: unknown) => {
    // Opening the app reports the vault's trouble as before.
    console.error('[vaults] could not check the tab vault', error);
    return undefined;
  });
  return pickerReason;
}

/** For tests: forget the vault this module resolved. */
export function resetBrowserTabVault(): void {
  tabVault = undefined;
  pickerReason = undefined;
}
