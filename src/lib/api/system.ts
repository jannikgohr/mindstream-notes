/**
 * System introspection. Mirror of src-tauri/src/system.rs.
 */

import {
  assertRecord,
  assertString,
  assertVoid,
  isTauri,
  optionalString,
  TauriCommandName,
  invokeTauri
} from './core';

const INSTALL_SOURCES = [
  'appimage',
  'deb',
  'rpm',
  'msi',
  'nsis',
  'macos',
  'google-play',
  'sideload',
  'unknown'
] as const;

export type InstallSource = (typeof INSTALL_SOURCES)[number];

/** How this copy was installed: the package format, or the Android store. */
export async function installSource(): Promise<InstallSource> {
  const value = await invokeTauri<unknown>(TauriCommandName.InstallSource);
  if (!INSTALL_SOURCES.includes(value as InstallSource))
    throw new Error(`unknown install source ${String(value)}`);
  return value as InstallSource;
}

export interface LatestRelease {
  version: string;
  lastBreaking: string | null;
  upgradeNotes: string | null;
}

/**
 * The newest release in the updater manifest, fetched without the updater
 * plugin, for installs the plugin can't update.
 */
export async function latestRelease(): Promise<LatestRelease> {
  const reply = assertRecord(
    await invokeTauri<unknown>(TauriCommandName.LatestRelease),
    'latest release'
  );
  return {
    version: assertString(reply.version, 'release version'),
    lastBreaking: optionalString(reply.lastBreaking, 'last breaking'),
    upgradeNotes: optionalString(reply.upgradeNotes, 'upgrade notes')
  };
}

/**
 * Reboot the app process via the native Android restart bridge (see
 * src-tauri/src/app_restart.rs). Used by the mobile vault switch to
 * reload into the newly-activated vault — desktop relaunches through
 * `@tauri-apps/plugin-process` instead and never calls this.
 *
 * The `restart_app` command only exists on Android, so on any other
 * target (desktop, browser dev) the invoke rejects; callers treat that
 * as "couldn't restart automatically" and fall back to a manual-relaunch
 * notice. A successful call never resolves — the process is killed.
 */
export async function restartApp(): Promise<void> {
  if (!isTauri()) return;
  assertVoid(
    await invokeTauri<unknown>(TauriCommandName.RestartApp),
    'restart_app response'
  );
}
