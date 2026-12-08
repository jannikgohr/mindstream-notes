/**
 * Create, rename, delete and open the browser's vaults. The app's profile
 * commands land here in a browser (see `$lib/api/profiles`).
 */
import type { Profile, ProfilesView } from '$lib/api/profiles';
import { forgetSession } from './credentials';
import {
  VaultWindowStatus,
  type VaultWindowState
} from '$lib/api/vault-window-state';
import { NAMED_COLORS } from '$lib/settings/theme-presets';
import { tUi } from '$lib/settings/i18n.svelte';
import { vaultTileColor } from '$lib/vaults/tile';
import { vaultNamespace } from './namespace';
import {
  browserTabVaultId,
  browserVaultUrl,
  FIRST_VAULT_ID,
  readVaultIndex,
  withVaultIndex,
  writeVaultIndex,
  type BrowserVaultIndex
} from './vaults';

function namespaceOf(id: string) {
  return vaultNamespace(id === FIRST_VAULT_ID ? {} : { vaultId: id });
}

function find(index: BrowserVaultIndex, id: string): Profile {
  const vault = index.vaults.find((entry) => entry.id === id);
  if (!vault) throw new Error(`unknown vault: ${id}`);
  return vault;
}

function cleanName(name: string): string {
  const trimmed = name.trim();
  if (!trimmed) throw new Error('vault name cannot be empty');
  return trimmed;
}

/** `assign_colors` in profiles.rs: each vault keeps the colour it was given,
 * and up to eight vaults never share one. */
export function assignColors(vaults: Profile[]): void {
  const taken = new Set(vaults.map((vault) => vault.color));
  for (const vault of vaults) {
    if (vault.color) continue;
    let slot = vaultTileColor(vault.id);
    if (NAMED_COLORS.some((color) => !taken.has(color)))
      while (taken.has(NAMED_COLORS[slot]))
        slot = (slot + 3) % NAMED_COLORS.length;
    vault.color = NAMED_COLORS[slot];
    taken.add(vault.color);
  }
}

export function listBrowserVaults(): ProfilesView {
  const active = browserTabVaultId();
  // A tab decides its own vault, so deleting the one new tabs open is fine:
  // they open the deleting tab's vault instead.
  return {
    active,
    index_active: active,
    profiles: readVaultIndex().vaults
  };
}

export async function createBrowserVault(name: string): Promise<Profile> {
  const clean = cleanName(name);
  return withVaultIndex((index) => {
    const vault: Profile = {
      id: crypto.randomUUID(),
      name: clean,
      created_at: new Date().toISOString()
    };
    const vaults = [...index.vaults, vault];
    assignColors(vaults);
    writeVaultIndex({ ...index, vaults });
    return vault;
  });
}

export async function renameBrowserVault(
  id: string,
  name: string
): Promise<Profile> {
  const clean = cleanName(name);
  return withVaultIndex((index) => {
    const renamed = { ...find(index, id), name: clean };
    writeVaultIndex({
      ...index,
      vaults: index.vaults.map((vault) => (vault.id === id ? renamed : vault))
    });
    return renamed;
  });
}

/** New tabs open `id` from now on. */
export function setLastBrowserVault(id: string): Promise<void> {
  return withVaultIndex((index) => {
    find(index, id);
    writeVaultIndex({ ...index, last: id });
  });
}

async function heldLocks(): Promise<Set<string>> {
  const { held = [] } = await navigator.locks.query();
  return new Set(held.map((lock) => lock.name ?? ''));
}

/** Which vaults a tab owns, this one included. */
export async function browserVaultWindowState(): Promise<VaultWindowState> {
  const held = await heldLocks();
  return {
    supervised: true,
    vaults: readVaultIndex()
      .vaults.filter((vault) => held.has(namespaceOf(vault.id).lock))
      .map((vault) => ({
        vaultId: vault.id,
        status: VaultWindowStatus.Ready
      }))
  };
}

/** A page can't bring another tab forward, so a vault open in one is refused. */
export async function openBrowserVault(
  id: string,
  inThisTab: boolean
): Promise<void> {
  if (id === browserTabVaultId()) return;
  const vault = find(readVaultIndex(), id);
  if ((await heldLocks()).has(namespaceOf(id).lock))
    throw new Error(tUi('vault.open.otherTab').replace('{name}', vault.name));
  const url = browserVaultUrl(id);
  if (inThisTab) {
    // As when the app closes a vault window: editors, layout and settings
    // first, rather than whatever the unload gets to.
    const [{ flushBeforeAppClose }, { flushSettingsWrites }] =
      await Promise.all([
        import('$lib/editor/suspend-flush'),
        import('$lib/settings/store.svelte')
      ]);
    await flushBeforeAppClose();
    await flushSettingsWrites();
    location.assign(url);
    return;
  }
  if (!window.open(url, '_blank')) throw new Error(tUi('vault.open.blocked'));
}

async function removeDirectory(name: string): Promise<void> {
  const root = await navigator.storage.getDirectory();
  try {
    await root.removeEntry(name, { recursive: true });
  } catch (error) {
    if (!(error instanceof DOMException && error.name === 'NotFoundError'))
      throw error;
  }
}

/**
 * Everything the browser keeps for one vault outside its OPFS directory: its
 * recovery journal and every key ending in `:vault:<id>` (settings, layout,
 * preferences, plugin switches). Name new per-vault keys that way, or forget
 * them here. Its saved sign-in goes before the vault leaves the list.
 */
function forgetVaultState(id: string): void {
  const { draft, source, archive } = namespaceOf(id);
  for (const key of Object.keys(localStorage))
    if (
      key.endsWith(`:vault:${id}`) ||
      key.startsWith(draft) ||
      key.startsWith(source) ||
      key.startsWith(archive)
    )
      localStorage.removeItem(key);
}

/**
 * Takes the vault's lock first, so no tab has it open or opens it meanwhile;
 * opening checks the list under the list's lock, which this holds throughout.
 */
export async function deleteBrowserVault(id: string): Promise<void> {
  if (id === browserTabVaultId())
    throw new Error(
      'cannot delete the vault open in this tab — switch to another vault first'
    );
  await withVaultIndex(async (index) => {
    const vault = find(index, id);
    if (index.vaults.length <= 1)
      throw new Error('cannot delete the last vault');
    const names = namespaceOf(id);
    await navigator.locks.request(
      names.lock,
      { ifAvailable: true },
      async (lock) => {
        if (!lock)
          throw new Error(
            tUi('vault.open.otherTab').replace('{name}', vault.name)
          );
        // A listed vault signed out is better than a sign-in nothing lists.
        try {
          await forgetSession(id);
        } catch (error) {
          console.warn('[vaults] saved sign-in left as it was', error);
        }
        // Out of the list first: a tab closed halfway leaves unused files,
        // never a listed vault without its notes.
        writeVaultIndex({
          last: index.last === id ? browserTabVaultId() : index.last,
          vaults: index.vaults.filter((entry) => entry.id !== id)
        });
        try {
          (await import('$lib/api/onboarding')).releaseBrowserOnboarding(id);
        } catch (error) {
          console.warn('[vaults] setup record left as it was', error);
        }
        await removeDirectory(names.directory);
        forgetVaultState(id);
      }
    );
  });
}
