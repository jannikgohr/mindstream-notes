import { assertRequiredString } from '$lib/validation';
/**
 * Data & Backup bridge — mirrors src-tauri/src/data.rs.
 *
 * Currently three calls:
 *   - openDataFolder: reveal the app data dir in the OS file manager
 *   - openLogFolder: the same for the folder of the log files
 *   - trashCounts:    how many notes/folders the trash holds (recursive)
 *   - emptyTrash:     purge every item under the trash collection
 *
 * Browser trash operations use the persistent SQLite worker. Opening OS
 * folders and native backup dialogs remains specific to Tauri.
 */

import {
  assertBoolean,
  assertNumber,
  assertRecord,
  assertString,
  assertVoid,
  isTauri,
  invokeOrFallback,
  optionalString,
  TauriCommandName,
  invokeTauri
} from './core';
import { browserStorageEnabled } from '../browser/commands';
import { pickFiles } from '../browser/pick-files';
import { downloadBlob } from './file-export';
import { mockApi } from './mock-store';

export interface TrashCounts {
  notes: number;
  folders: number;
}

export async function openDataFolder(): Promise<void> {
  if (!isTauri()) return;
  assertVoid(
    await invokeTauri<unknown>(TauriCommandName.OpenDataFolder),
    'open_data_folder response'
  );
}

export async function openLogFolder(): Promise<void> {
  if (!isTauri()) return;
  assertVoid(
    await invokeTauri<unknown>(TauriCommandName.OpenLogFolder),
    'open_log_folder response'
  );
}

/**
 * Reveal an arbitrary directory in the OS file manager. Used by the
 * export-result dialog's "Open location" button — the path here came
 * from `pickExportDir()`, so it's already user-chosen.
 */
export async function openFolder(path: string): Promise<void> {
  assertRequiredString(path, 'path');
  if (!isTauri()) return;
  assertVoid(
    await invokeTauri<unknown>(TauriCommandName.OpenFolder, { path }),
    'open_folder response'
  );
}

/** What the trash holds, or only what went in more than `olderThanDays` ago. */
export async function trashCounts(
  olderThanDays?: number
): Promise<TrashCounts> {
  return invokeOrFallback(
    TauriCommandName.TrashCounts,
    olderThanDays === undefined ? undefined : { olderThanDays },
    () => mockApi.trashCounts(),
    parseTrashCounts
  );
}

export async function emptyTrash(): Promise<TrashCounts> {
  return invokeOrFallback(
    TauriCommandName.EmptyTrash,
    undefined,
    () => mockApi.emptyTrash(),
    parseTrashCounts
  );
}

/**
 * Tell the Rust scheduler this device's retention preference, which counts
 * in a vault without an account. `days = 0` keeps trash (used for the "Forever" option).
 * No-op outside Tauri: a browser tab sweeps on its own timer.
 */
export async function setTrashRetention(days: number): Promise<void> {
  assertNonNegativeInteger(days, 'days');
  if (!isTauri()) return;
  assertVoid(
    await invokeTauri<unknown>(TauriCommandName.SetTrashRetention, { days }),
    'set_trash_retention response'
  );
}

/** How long the account keeps trash, in days, zero for forever. */
export interface AccountRetention {
  /** As a sync last read it. Null while nobody has chosen one. */
  days: number | null;
  /** This device's change, until a sync has written it. */
  pick: number | null;
  /** Whether a sync has read it since the app started. */
  read: boolean;
  /** Whether the vault holds an account's data, signed in or not. */
  held: boolean;
}

const NO_ACCOUNT: AccountRetention = {
  days: null,
  pick: null,
  read: false,
  held: false
};

/**
 * Hand over this device's own setting, null when the user never chose one.
 * It counts once per sign-in, and only if it keeps trash longer than the
 * account's value.
 */
export function settleTrashRetention(
  days: number | null,
  signedIn: boolean
): Promise<AccountRetention> {
  return invokeOrFallback(
    TauriCommandName.SettleTrashRetention,
    { days, signedIn },
    () => NO_ACCOUNT,
    parseAccountRetention
  );
}

/**
 * Change the account's value. The next sync writes it. `shown` is what the
 * user was looking at, null for an account without a value: if a sync has read
 * another one since, the longer stays.
 */
export function chooseTrashRetention(
  days: number,
  shown: number | null
): Promise<AccountRetention> {
  return invokeOrFallback(
    TauriCommandName.ChooseTrashRetention,
    { days, shown },
    () => NO_ACCOUNT,
    parseAccountRetention
  );
}

/**
 * Run the retention sweep right now, so nobody waits up to an hour for the
 * scheduler's. Returns how many top-level trash items went. Signed in, the
 * backend goes by the account's value and `days` does not matter; the
 * native app works out by itself whether it is.
 */
export async function sweepTrashRetention(
  days: number,
  signedIn: boolean
): Promise<number> {
  assertNonNegativeInteger(days, 'days');
  if (days === 0) return 0;
  return invokeOrFallback(
    TauriCommandName.SweepTrashRetention,
    isTauri() ? { days } : { days, signedIn },
    () => 0,
    (value) => assertNumber(value, 'sweep_trash_retention response')
  );
}

// ---------- Backup export (Slice A) ----------

export interface BackupCounts {
  notes: number;
  folders: number;
  assets_bytes: number;
}

export interface BackupReport {
  /** Null for a browser download, which leaves no path to show. */
  destination: string | null;
  counts: BackupCounts;
  account_present: boolean;
}

/**
 * Pop the Save-As dialog (defaults to `<app_data>/backups/`), then
 * run the export to whatever path the user picks. Returns `null` if
 * the user cancelled the dialog — the caller should stay quiet in
 * that case, not surface a "backup failed" toast.
 */
export async function backupNow(): Promise<BackupReport | null> {
  if (!isTauri()) return browserStorageEnabled() ? downloadBackup() : null;
  return parseNullableBackupReport(
    await invokeTauri<unknown>(TauriCommandName.BackupNow)
  );
}

async function downloadBackup(): Promise<BackupReport> {
  const { backupBrowserVault } = await import('../browser/vault');
  const backup = await backupBrowserVault();
  downloadBlob(backup.archive, backup.filename);
  return {
    destination: null,
    counts: backup.counts,
    account_present: backup.accountPresent
  };
}

// ---------- Backup import (Slices B/C/D) ----------

export interface AccountDisplay {
  username: string | null;
  server_url: string | null;
}

export interface ImportPreview {
  token: string;
  backup_counts: BackupCounts;
  current_counts: BackupCounts;
  backup_app_version: string;
  backup_created_at: string;
  same_account: boolean;
  backup_account: AccountDisplay | null;
  current_account: AccountDisplay | null;
  portable: boolean;
  plugin_packages: number;
  plugin_data_bytes: number;
}

export interface RestoreStaged {
  restart_required: boolean;
  sanitized: boolean;
}

export interface MergeReport {
  folders_added: number;
  notes_added: number;
  assets_added: number;
  notes_orphaned: number;
}

/**
 * Pop the file picker for a backup zip; extract + validate + return a
 * preview struct. `null` means the user cancelled the picker.
 */
export async function importBegin(): Promise<ImportPreview | null> {
  if (!isTauri()) {
    if (!browserStorageEnabled()) return null;
    const picked = await pickFiles((input) => {
      input.accept = 'application/zip,.zip';
    });
    const archive = picked?.[0];
    if (!archive) return null;
    const { stageBrowserBackup } = await import('../browser/vault');
    return parseImportPreview(await stageBrowserBackup(archive));
  }
  return parseNullableImportPreview(
    await invokeTauri<unknown>(TauriCommandName.ImportBegin)
  );
}

/** Drop the staging dir created by `importBegin`. Safe on stale tokens. */
export async function importCleanup(token: string): Promise<void> {
  assertRequiredString(token, 'token');
  if (!isTauri()) {
    if (browserStorageEnabled()) {
      const { discardBrowserBackup } = await import('../browser/vault');
      await discardBrowserBackup(token);
    }
    return;
  }
  assertVoid(
    await invokeTauri<unknown>(TauriCommandName.ImportCleanup, { token }),
    'import_cleanup response'
  );
}

/**
 * Stage a replace-all restore. The Rust side moves the staged DB
 * into pending-restore.db and writes the sentinel; the app needs a
 * relaunch to actually swap the files in.
 */
export async function importRestore(
  token: string,
  sameAccount: boolean,
  includeDevice = false,
  confirmSafetyCopy?: () => Promise<boolean>
): Promise<RestoreStaged | null> {
  assertRequiredString(token, 'token');
  if (typeof sameAccount !== 'boolean') {
    throw new Error('sameAccount must be a boolean');
  }
  if (typeof includeDevice !== 'boolean')
    throw new Error('includeDevice must be a boolean');
  if (!isTauri()) {
    if (!browserStorageEnabled())
      return { restart_required: false, sanitized: !sameAccount };
    // Browsers cannot tell us whether a download was saved or cancelled.
    // Require the user to check the safety copy before replacing their vault.
    if (!confirmSafetyCopy)
      throw new Error(
        'A saved safety backup must be confirmed before restoring.'
      );
    await downloadBackup();
    if (!(await confirmSafetyCopy())) return null;
    const { restoreBrowserBackup } = await import('../browser/vault');
    return {
      restart_required: false,
      sanitized: await restoreBrowserBackup(token, sameAccount)
    };
  }
  return parseRestoreStaged(
    await invokeTauri<unknown>(TauriCommandName.ImportRestore, {
      token,
      sameAccount,
      includeDevice
    })
  );
}

/**
 * In-process merge: copy missing items from the staged DB into the
 * live one. No restart needed. Sync metadata is always stripped.
 */
export async function importMerge(token: string): Promise<MergeReport> {
  assertRequiredString(token, 'token');
  if (!isTauri()) {
    if (browserStorageEnabled()) {
      const { mergeBrowserBackup } = await import('../browser/vault');
      return parseMergeReport(await mergeBrowserBackup(token));
    }
    return {
      folders_added: 0,
      notes_added: 0,
      assets_added: 0,
      notes_orphaned: 0
    };
  }
  return parseMergeReport(
    await invokeTauri<unknown>(TauriCommandName.ImportMerge, { token })
  );
}

function assertNonNegativeInteger(value: number, context: string): void {
  if (!Number.isInteger(value) || value < 0) {
    throw new Error(`${context} must be a non-negative integer`);
  }
}

function parseTrashCounts(value: unknown): TrashCounts {
  const raw = assertRecord(value, 'trash counts');
  return {
    notes: assertNumber(raw.notes, 'trash counts.notes'),
    folders: assertNumber(raw.folders, 'trash counts.folders')
  };
}

function parseAccountRetention(value: unknown): AccountRetention {
  const raw = assertRecord(value, 'account retention');
  const days = (field: 'days' | 'pick') =>
    raw[field] === null
      ? null
      : assertNumber(raw[field], `account retention.${field}`);
  return {
    days: days('days'),
    pick: days('pick'),
    read: assertBoolean(raw.read, 'account retention.read'),
    held: assertBoolean(raw.held, 'account retention.held')
  };
}

function parseBackupCounts(value: unknown, context: string): BackupCounts {
  const raw = assertRecord(value, context);
  return {
    notes: assertNumber(raw.notes, `${context}.notes`),
    folders: assertNumber(raw.folders, `${context}.folders`),
    assets_bytes: assertNumber(raw.assets_bytes, `${context}.assets_bytes`)
  };
}

function parseBackupReport(value: unknown): BackupReport {
  const raw = assertRecord(value, 'backup report');
  return {
    destination: assertString(raw.destination, 'backup report.destination'),
    counts: parseBackupCounts(raw.counts, 'backup report.counts'),
    account_present: assertBoolean(
      raw.account_present,
      'backup report.account_present'
    )
  };
}

function parseNullableBackupReport(value: unknown): BackupReport | null {
  if (value === null || value === undefined) return null;
  return parseBackupReport(value);
}

function parseAccountDisplay(value: unknown, context: string): AccountDisplay {
  const raw = assertRecord(value, context);
  return {
    username: optionalString(raw.username, `${context}.username`),
    server_url: optionalString(raw.server_url, `${context}.server_url`)
  };
}

function parseNullableAccountDisplay(
  value: unknown,
  context: string
): AccountDisplay | null {
  if (value === null || value === undefined) return null;
  return parseAccountDisplay(value, context);
}

function parseImportPreview(value: unknown): ImportPreview {
  const raw = assertRecord(value, 'import preview');
  return {
    token: assertString(raw.token, 'import preview.token'),
    backup_counts: parseBackupCounts(
      raw.backup_counts,
      'import preview.backup_counts'
    ),
    current_counts: parseBackupCounts(
      raw.current_counts,
      'import preview.current_counts'
    ),
    backup_app_version: assertString(
      raw.backup_app_version,
      'import preview.backup_app_version'
    ),
    backup_created_at: assertString(
      raw.backup_created_at,
      'import preview.backup_created_at'
    ),
    same_account: assertBoolean(
      raw.same_account,
      'import preview.same_account'
    ),
    backup_account: parseNullableAccountDisplay(
      raw.backup_account,
      'import preview.backup_account'
    ),
    current_account: parseNullableAccountDisplay(
      raw.current_account,
      'import preview.current_account'
    ),
    portable:
      raw.portable === undefined
        ? false
        : assertBoolean(raw.portable, 'import preview.portable'),
    plugin_packages:
      raw.plugin_packages === undefined
        ? 0
        : assertNumber(raw.plugin_packages, 'import preview.plugin_packages'),
    plugin_data_bytes:
      raw.plugin_data_bytes === undefined
        ? 0
        : assertNumber(
            raw.plugin_data_bytes,
            'import preview.plugin_data_bytes'
          )
  };
}

function parseNullableImportPreview(value: unknown): ImportPreview | null {
  if (value === null || value === undefined) return null;
  return parseImportPreview(value);
}

function parseRestoreStaged(value: unknown): RestoreStaged {
  const raw = assertRecord(value, 'restore staged');
  return {
    restart_required: assertBoolean(
      raw.restart_required,
      'restore staged.restart_required'
    ),
    sanitized: assertBoolean(raw.sanitized, 'restore staged.sanitized')
  };
}

function parseMergeReport(value: unknown): MergeReport {
  const raw = assertRecord(value, 'merge report');
  return {
    folders_added: assertNumber(
      raw.folders_added,
      'merge report.folders_added'
    ),
    notes_added: assertNumber(raw.notes_added, 'merge report.notes_added'),
    assets_added: assertNumber(raw.assets_added, 'merge report.assets_added'),
    notes_orphaned: assertNumber(
      raw.notes_orphaned,
      'merge report.notes_orphaned'
    )
  };
}
