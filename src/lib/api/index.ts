/**
 * Typed bridges to the Rust backend, organised by domain.
 *
 * All Tauri command shapes here mirror the serde types in src-tauri/src/.
 * In the browser fallback (`pnpm dev` outside Tauri) calls hit a small
 * in-memory store seeded with the same demo content the Rust seed inserts,
 * so the UI works for smoke tests without spinning up Tauri.
 */

export * from './core';
export * from './notes';
export * from './search';
export * from './pdf-text';
export * from './history';
export * from './content-stats';
export * from './assets';
export * from './collections';
export * from './tree-batch';
export * from './drawing';
export * from './tree';
export * from './layout';
export * from './window';
export * from './auth.svelte';
export * from './sync';
export * from './system';
export * from './desktop-settings';
export * from './profiles';
export * from './hotkeys';
export * from './server-urls';
export * from './sharing';
export { pickExportDir } from './notes-export';
export {
  cancelImport,
  detectImportSource,
  pickImportFile,
  pickImportFolder,
  runImport,
  DEFAULT_MAX_ATTACHMENT_BYTES,
  IMPORT_SOURCE_KINDS
} from './notes-import';
export type {
  DetectedSource,
  ImportOptions,
  ImportProgress,
  ImportReport,
  ImportSourceKind,
  UnresolvedLinksPolicy
} from './notes-import';
export {
  openDataFolder,
  openLogFolder,
  openFolder,
  trashCounts,
  emptyTrash as emptyTrashCmd,
  setTrashRetention,
  settleTrashRetention,
  chooseTrashRetention,
  sweepTrashRetention,
  backupNow,
  importBegin,
  importCleanup,
  importRestore,
  importMerge,
  type TrashCounts,
  type AccountRetention,
  type BackupCounts,
  type BackupReport,
  type AccountDisplay,
  type ImportPreview,
  type RestoreStaged,
  type MergeReport
} from './data';
