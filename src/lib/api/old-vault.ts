/**
 * The one-time import of a vault from Mindstream 0.4, see
 * src-tauri/storage-core/src/old_vault.rs. Remove after 0.5.x.
 */

import {
  assertBoolean,
  assertNumber,
  assertRecord,
  assertString,
  assertStringArray,
  invokeTauri,
  isTauri,
  TauriCommandName
} from './core';
import { browserStorageEnabled } from '../browser/commands';

export type OldVaultOutcome =
  | {
      status: 'imported';
      source: string;
      notes: number;
      folders: number;
      attachments: number;
      sharedFolders: string[];
    }
  | { status: 'tooOld'; source: string; version: number }
  | { status: 'failed'; source: string; message: string; retry: boolean };

export async function oldVaultPending(): Promise<boolean> {
  if (isTauri())
    return assertBoolean(
      await invokeTauri<unknown>(TauriCommandName.OldVaultPending),
      'old_vault_pending'
    );
  if (!browserStorageEnabled()) return false;
  const { browserOldVaultPending } = await import('../browser/vault');
  return browserOldVaultPending();
}

export async function importOldVault(): Promise<OldVaultOutcome | null> {
  let value: unknown;
  if (isTauri()) {
    value = await invokeTauri<unknown>(TauriCommandName.ImportOldVault);
  } else if (browserStorageEnabled()) {
    const { importOldBrowserVault } = await import('../browser/vault');
    value = await importOldBrowserVault();
  } else {
    return null;
  }
  return value === null ? null : parseOutcome(value);
}

export interface VaultOutcome {
  /** Null for the vault whose window shows it. */
  vault: string | null;
  outcome: OldVaultOutcome;
}

/**
 * What the app imported at start for every vault on the device. They stay
 * until dismissed. Only the desktop app has several vaults.
 */
export async function oldVaultResults(): Promise<VaultOutcome[]> {
  if (!isTauri()) return [];
  const value = await invokeTauri<unknown>(TauriCommandName.OldVaultResults);
  if (!Array.isArray(value)) throw new Error('old vault results');
  return value.map((item: unknown) => {
    const record = assertRecord(item, 'old vault result');
    return {
      vault: assertString(record.vault, 'vault'),
      outcome: parseOutcome(record.outcome)
    };
  });
}

export async function dismissOldVaultResults(): Promise<void> {
  if (isTauri())
    await invokeTauri<unknown>(TauriCommandName.DismissOldVaultResults);
}

export function parseOutcome(value: unknown): OldVaultOutcome {
  const record = assertRecord(value, 'old vault import');
  const source = assertString(record.source, 'source');
  switch (record.status) {
    case 'imported':
      return {
        status: 'imported',
        source,
        notes: assertNumber(record.notes, 'notes'),
        folders: assertNumber(record.folders, 'folders'),
        attachments: assertNumber(record.attachments, 'attachments'),
        sharedFolders: assertStringArray(record.sharedFolders, 'sharedFolders')
      };
    case 'tooOld':
      return {
        status: 'tooOld',
        source,
        version: assertNumber(record.version, 'version')
      };
    case 'failed':
      return {
        status: 'failed',
        source,
        message: assertString(record.message, 'message'),
        retry: assertBoolean(record.retry, 'retry')
      };
    default:
      throw new Error(
        `unknown old vault import status ${String(record.status)}`
      );
  }
}
