import {
  assertRecord,
  assertString,
  assertVoid,
  TauriCommandName,
  invokeOrFallback
} from './core';
import {
  browserTabVaultId,
  browserVaultsEnabled,
  readVaultIndex
} from '$lib/browser/vaults';
import { isBrowserDemo } from '$lib/browser/demo';

const manage = () => import('$lib/browser/vault-manage');

/**
 * A user vault (called a "profile" in the Rust layer). Each vault is a
 * self-contained data directory with its own notes DB, sync session and
 * settings. Mirrors `profiles::Profile` in src-tauri.
 */
export interface Profile {
  id: string;
  name: string;
  created_at: string;
  /** The tile's named colour, stored once by the backend (NAMED_COLORS). */
  color?: string;
}

/** Mirrors `profiles::ProfilesView` — the list plus live and persisted active ids. */
export interface ProfilesView {
  active: string;
  index_active: string;
  profiles: Profile[];
}

/**
 * A browser keeps its vault list in localStorage (`$lib/browser/vaults`). The
 * UI fixtures and QA have one "Default" vault that is always active, the demo
 * one called "Demo".
 */
async function fallbackView(): Promise<ProfilesView> {
  if (browserVaultsEnabled()) {
    const active = browserTabVaultId();
    return {
      active,
      index_active: active,
      profiles: readVaultIndex().vaults
    };
  }
  return {
    active: 'default',
    index_active: 'default',
    profiles: [
      {
        id: 'default',
        name: isBrowserDemo() ? 'Demo' : 'Default',
        created_at: ''
      }
    ]
  };
}

export function listProfiles(): Promise<ProfilesView> {
  return invokeOrFallback<ProfilesView>(
    TauriCommandName.ListProfiles,
    undefined,
    fallbackView,
    parseProfilesView
  );
}

export function createProfile(name: string): Promise<Profile> {
  return invokeOrFallback<Profile>(
    TauriCommandName.CreateProfile,
    { name },
    async () =>
      browserVaultsEnabled()
        ? (await manage()).createBrowserVault(name)
        : {
            id: `local-${Date.now()}`,
            name: name.trim(),
            created_at: ''
          },
    parseProfile
  );
}

export function switchProfile(id: string): Promise<void> {
  return invokeOrFallback<void>(
    TauriCommandName.SwitchProfile,
    { id },
    async () => {
      if (browserVaultsEnabled())
        await (await manage()).setLastBrowserVault(id);
    },
    (value) => assertVoid(value, 'switch_profile response')
  );
}

/** Open or focus a supervised vault, keeping this worker and its editors alive. */
export function openProfileWindow(
  id: string,
  inThisWindow = false
): Promise<void> {
  return invokeOrFallback<void>(
    TauriCommandName.OpenProfileWindow,
    inThisWindow ? { id, inThisWindow: true } : { id },
    async () => {
      if (!browserVaultsEnabled())
        throw new Error('Concurrent vault windows require the desktop runtime');
      await (await manage()).openBrowserVault(id, inThisWindow);
    },
    (value) => assertVoid(value, 'open_profile_window response')
  );
}

export function renameProfile(id: string, name: string): Promise<Profile> {
  return invokeOrFallback<Profile>(
    TauriCommandName.RenameProfile,
    { id, name },
    async () =>
      browserVaultsEnabled()
        ? (await manage()).renameBrowserVault(id, name)
        : {
            id,
            name: name.trim(),
            created_at: ''
          },
    parseProfile
  );
}

export function deleteProfile(id: string): Promise<void> {
  return invokeOrFallback<void>(
    TauriCommandName.DeleteProfile,
    { id },
    async () => {
      if (browserVaultsEnabled()) await (await manage()).deleteBrowserVault(id);
    },
    (value) => assertVoid(value, 'delete_profile response')
  );
}

function parseProfile(value: unknown): Profile {
  const raw = assertRecord(value, 'profile');
  return {
    id: assertString(raw.id, 'profile.id'),
    name: assertString(raw.name, 'profile.name'),
    created_at: assertString(raw.created_at, 'profile.created_at'),
    ...(raw.color == null
      ? {}
      : { color: assertString(raw.color, 'profile.color') })
  };
}

function parseProfiles(value: unknown): Profile[] {
  if (!Array.isArray(value)) throw new Error('profiles must be an array');
  return value.map(parseProfile);
}

function parseProfilesView(value: unknown): ProfilesView {
  const raw = assertRecord(value, 'profiles view');
  return {
    active: assertString(raw.active, 'profiles view.active'),
    index_active: assertString(raw.index_active, 'profiles view.index_active'),
    profiles: parseProfiles(raw.profiles)
  };
}
