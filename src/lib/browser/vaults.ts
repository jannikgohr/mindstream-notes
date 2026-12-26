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

/** Each vault's entry, kept a second time for a list that gets damaged. */
const ENTRY_KEY_PREFIX = 'mindstream:vault-entry:v1:vault:';

/** An entry with a usable id. One whose name is gone is read from its own
 *  key, and named after its id if that has none either. */
function parseVault(value: unknown): Profile | undefined {
  if (!isRecord(value) || !isTestVaultId(value.id)) return undefined;
  if (typeof value.name !== 'string' || !value.name.trim())
    return storedEntry(value.id);
  return {
    id: value.id,
    name: value.name,
    created_at: typeof value.created_at === 'string' ? value.created_at : '',
    ...(typeof value.color === 'string' ? { color: value.color } : {})
  };
}

function storedEntry(id: string): Profile {
  const unnamed =
    id === FIRST_VAULT_ID
      ? { ...FIRST_VAULT }
      : { id, name: id, created_at: '' };
  try {
    const entry: unknown = JSON.parse(
      localStorage.getItem(ENTRY_KEY_PREFIX + id) ?? 'null'
    );
    return isRecord(entry) &&
      typeof entry.name === 'string' &&
      entry.name.trim()
      ? (parseVault({ ...entry, id }) ?? unnamed)
      : unnamed;
  } catch {
    return unnamed;
  }
}

function storeEntries(vaults: Profile[]): void {
  try {
    for (const vault of vaults)
      localStorage.setItem(ENTRY_KEY_PREFIX + vault.id, JSON.stringify(vault));
  } catch (error) {
    // The list itself is saved, and only a damaged one needs these.
    console.warn('[vaults] could not keep a copy of the list', error);
  }
}

const FIRST_VAULT: Profile = {
  id: FIRST_VAULT_ID,
  name: 'Default',
  created_at: ''
};

/** The entries it can read, which may be none, and the vault it names last. */
function readEntries(raw: string): { last: unknown; vaults: Profile[] } {
  let value: unknown;
  try {
    value = JSON.parse(raw);
  } catch {
    value = undefined;
  }
  const entries =
    isRecord(value) && Array.isArray(value.vaults) ? value.vaults : [];
  const vaults: Profile[] = [];
  for (const entry of entries) {
    const vault = parseVault(entry);
    if (vault && !vaults.some((other) => other.id === vault.id))
      vaults.push(vault);
  }
  return { last: isRecord(value) ? value.last : undefined, vaults };
}

function toIndex(last: unknown, vaults: Profile[]): BrowserVaultIndex {
  if (vaults.length === 0) vaults = [{ ...FIRST_VAULT }];
  return {
    last: vaults.some((vault) => vault.id === last)
      ? (last as string)
      : vaults[0].id,
    vaults
  };
}

/** Every entry it can read. A list with none names the first vault, as an
 *  origin without a list does. */
export function parseVaultIndex(raw: string): BrowserVaultIndex {
  const { last, vaults } = readEntries(raw);
  return toIndex(last, vaults);
}

export function readVaultIndex(): BrowserVaultIndex {
  const raw = localStorage.getItem(INDEX_KEY);
  if (raw === null)
    return { last: FIRST_VAULT_ID, vaults: [{ ...FIRST_VAULT }] };
  return parseVaultIndex(raw);
}

export function writeVaultIndex(index: BrowserVaultIndex): void {
  localStorage.setItem(INDEX_KEY, JSON.stringify(index));
  storeEntries(index.vaults);
}

function vaultDirectory(id: string): string {
  return vaultNamespace(id === FIRST_VAULT_ID ? {} : { vaultId: id }).directory;
}

const VAULT_ID = '[a-z0-9][a-z0-9-]{0,47}';
const NAMED_DIRECTORY = new RegExp(
  `^\\.mindstream-browser-vault-(${VAULT_ID})$`
);
const RECOVERY_KEY = new RegExp(
  `^mindstream:browser-vault:(?:(${VAULT_ID}):)?(?:draft|log|source|recovery):v1:`
);
const VAULT_KEY = new RegExp(`:vault:(${VAULT_ID})$`);

/** The vault a key belongs to. A recovery key names its vault up front, and
 *  the note id after that may end in anything. */
function keyOwner(key: string): string | undefined {
  const recovery = RECOVERY_KEY.exec(key);
  if (recovery) return recovery[1] ?? FIRST_VAULT_ID;
  if (key.startsWith('mindstream:browser-')) return undefined;
  return VAULT_KEY.exec(key)?.[1];
}

/**
 * Everything the browser keeps for one vault outside its OPFS directory: its
 * recovery journal and every key ending in `:vault:<id>` (settings, layout,
 * preferences, plugin switches). Name new per-vault keys that way, or forget
 * them here.
 */
export function forgetVaultState(id: string): void {
  for (const key of Object.keys(localStorage))
    if (keyOwner(key) === id) localStorage.removeItem(key);
}

/** The ids of the vaults with a directory in OPFS. */
async function storedVaults(): Promise<Set<string>> {
  const root = await navigator.storage.getDirectory();
  const ids = new Set<string>();
  for await (const { kind, name } of (
    root as unknown as { values(): AsyncIterable<FileSystemHandle> }
  ).values()) {
    if (kind !== 'directory') continue;
    if (name === vaultDirectory(FIRST_VAULT_ID)) ids.add(FIRST_VAULT_ID);
    const named = NAMED_DIRECTORY.exec(name);
    if (named) ids.add(named[1]);
  }
  return ids;
}

/**
 * Bring the list in line with what is stored, holding the list's lock. A
 * vault with a directory and no entry is listed again, under its old name if
 * that was kept: better than notes nobody can reach. The keys of a vault with
 * neither are forgotten. Entries without a directory stay, since a vault gets
 * one only when it first opens. An origin without a list keeps none.
 */
async function reconcileHeld(): Promise<void> {
  const raw = localStorage.getItem(INDEX_KEY);
  if (raw === null) return;
  const read = readEntries(raw);
  const stored = await storedVaults();
  const vaults = [...read.vaults];
  for (const id of stored)
    if (!vaults.some((vault) => vault.id === id)) vaults.push(storedEntry(id));
  const next = toIndex(read.last, vaults);
  if (JSON.stringify(next) !== raw) writeVaultIndex(next);
  else storeEntries(next.vaults);
  const ids = new Set<string>();
  for (const key of Object.keys(localStorage)) {
    const owner = keyOwner(key);
    if (owner) ids.add(owner);
  }
  for (const id of ids)
    if (!next.vaults.some((vault) => vault.id === id)) forgetVaultState(id);
}

/** Run once as a tab opens: see `reconcileHeld`. */
export async function reconcileVaults(): Promise<void> {
  if (!browserVaultsEnabled() || !navigator.locks) return;
  if (localStorage.getItem(INDEX_KEY) === null) return;
  await navigator.locks.request(INDEX_LOCK, reconcileHeld);
}

let tabVault: string | undefined;

/** The vault this tab opened. It does not change until the page loads again. */
export function browserTabVaultId(): string {
  if (tabVault) return tabVault;
  if (!browserVaultsEnabled()) return FIRST_VAULT_ID;
  const index = readVaultIndex();
  const listed = (id: string | null) =>
    id !== null && index.vaults.some((vault) => vault.id === id);
  const requested = new URL(location.href).searchParams.get(VAULT_URL_PARAM);
  // An unlisted vault is never opened, which would create it.
  tabVault = listed(requested) ? requested! : index.last;
  return tabVault;
}

export function browserVaultListed(id: string): boolean {
  return readVaultIndex().vaults.some((vault) => vault.id === id);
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

/** Run a read-modify-write of the list while no other tab changes it. A
 *  damaged list is brought in line first, so the write keeps every vault. */
export async function withVaultIndex<T>(
  change: (index: BrowserVaultIndex) => T | Promise<T>
): Promise<T> {
  return await navigator.locks.request(INDEX_LOCK, async () => {
    const raw = localStorage.getItem(INDEX_KEY);
    if (raw !== null && JSON.stringify(parseVaultIndex(raw)) !== raw)
      await reconcileHeld();
    return await change(readVaultIndex());
  });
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

/** The vault lock and Web Locks client of the worker this tab ended last. An
 * ended worker holds the lock about 2 s longer, past the grace. */
export const ENDED_WORKER_KEY = 'mindstream:browser-vault:ended-worker';

export type PrewarmedDefaultStatus = 'opened' | 'busy' | 'failed';
let prewarmedDefaultOpen: Promise<PrewarmedDefaultStatus> | undefined;

/**
 * Let the startup prewarm report an optimistic default-vault open that already
 * acquired the vault's Web Lock in the worker, so `checkPickerReason` does not
 * mistake our own worker's lock for another tab.
 */
export function setPrewarmedDefaultOpen(
  pending: Promise<PrewarmedDefaultStatus> | undefined
): void {
  prewarmedDefaultOpen = pending;
}

export function rememberEndedWorker(lock: string, clientId: string): void {
  try {
    sessionStorage.setItem(
      ENDED_WORKER_KEY,
      JSON.stringify({ lock, clientId })
    );
  } catch {
    // The picker then waits the grace only.
  }
}

function endedWorker(): { lock?: unknown; clientId?: unknown } {
  try {
    return JSON.parse(sessionStorage.getItem(ENDED_WORKER_KEY) ?? '{}');
  } catch {
    return {};
  }
}

function forgetEndedWorker(): void {
  try {
    sessionStorage.removeItem(ENDED_WORKER_KEY);
  } catch {
    // Its worker is gone either way.
  }
}

/** Free once the lock is: right away, within the grace, or for as long as
 * the worker this tab ended still holds it. */
async function vaultFree(lock: string): Promise<boolean> {
  const ended = endedWorker();
  for (;;) {
    try {
      await navigator.locks.request(
        lock,
        { signal: AbortSignal.timeout(RELEASE_GRACE_MS) },
        () => {}
      );
      forgetEndedWorker();
      return true;
    } catch (error) {
      if (!(error instanceof DOMException && error.name === 'TimeoutError'))
        throw error;
    }
    const { held = [] } = await navigator.locks.query();
    const holder = held.find((entry) => entry.name === lock);
    if (
      holder &&
      (holder.clientId === undefined ||
        ended.lock !== lock ||
        ended.clientId !== holder.clientId)
    ) {
      forgetEndedWorker();
      return false;
    }
  }
}

async function checkPickerReason(): Promise<BrowserPickerReason | undefined> {
  if (prewarmedDefaultOpen) {
    const status = await prewarmedDefaultOpen;
    if (status === 'opened') return undefined;
  }
  try {
    await reconcileVaults();
  } catch (error) {
    console.warn('[vaults] could not check the list against storage', error);
  }
  const id = browserTabVaultId();
  const requested = new URL(location.href).searchParams.get(VAULT_URL_PARAM);
  if (requested !== null && requested !== id) {
    if (!browserVaultListed(requested)) return { kind: 'missing' };
    // This page chose its vault before the list was brought in line, and its
    // stores have read that one's settings.
    location.reload();
    return new Promise<never>(() => {});
  }
  if (!browserVaultListed(id)) return { kind: 'missing' };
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

/**
 * The vault was free when this tab looked and is not any more: another tab
 * took or deleted it before this one opened it. The app has not loaded yet,
 * so the picker shows after all.
 */
export function loseVaultBeforeOpen(kind: BrowserPickerReason['kind']): void {
  pickerReason = Promise.resolve(
    kind === 'missing' ? { kind } : { kind, id: browserTabVaultId() }
  );
}

/** For tests: forget the vault this module resolved. */
export function resetBrowserTabVault(): void {
  tabVault = undefined;
  pickerReason = undefined;
  prewarmedDefaultOpen = undefined;
}
