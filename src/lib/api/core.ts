import { invoke as tauriInvoke } from '@tauri-apps/api/core';
import { browserStorageEnabled, isBrowserCommand } from '../browser/commands';
import { commandWrites } from '../storage/command-access';
import { requireVaultAccess } from '../storage/vault-access.svelte';
import {
  noteImportRunning,
  whenNoImportRuns
} from '../storage/import-activity.svelte';

export enum CommandErrorCode {
  Database = 'database',
  Io = 'io',
  NotFound = 'notFound',
  InvalidArgument = 'invalidArgument',
  Tauri = 'tauri',
  Task = 'task',
  /** The sync server said no, or could not be asked. See `reason`. */
  Refused = 'refused',
  Unknown = 'unknown'
}

export interface CommandError {
  code: CommandErrorCode;
  message: string;
  /** Only with `Refused`: a fixed word for why, which
   *  `$lib/account/refusal` turns into a sentence. */
  reason?: string;
}

export enum TauriCommandName {
  GetOnboarding = 'get_onboarding',
  RestartOnboarding = 'restart_onboarding',
  SaveOnboardingStep = 'save_onboarding_step',
  FinishOnboarding = 'finish_onboarding',
  ListThemePresets = 'list_theme_presets',
  GetThemeAppearance = 'get_theme_appearance',
  SaveThemePreset = 'save_theme_preset',
  DeleteThemePreset = 'delete_theme_preset',
  AcceptShare = 'accept_share',
  AccountBeginAuthenticator = 'account_begin_authenticator',
  AccountChangePassword = 'account_change_password',
  AccountConfirmAuthenticator = 'account_confirm_authenticator',
  AccountEndOtherSessions = 'account_end_other_sessions',
  AccountEndSession = 'account_end_session',
  AccountNewBackupCodes = 'account_new_backup_codes',
  AccountNewRecoveryKey = 'account_new_recovery_key',
  AccountRecover = 'account_recover',
  AccountRemoveAuthenticator = 'account_remove_authenticator',
  AccountSaveSecretFile = 'account_save_secret_file',
  AccountSecurityStatus = 'account_security_status',
  AccountServerInfo = 'account_server_info',
  AccountSessions = 'account_sessions',
  AccountSignup = 'account_signup',
  AuditCorruptRemoteItems = 'audit_corrupt_remote_items',
  BackupNow = 'backup_now',
  CaptureCurrentNoteVersion = 'capture_current_note_version',
  CaptureNoteVersion = 'capture_note_version',
  ChooseTrashRetention = 'choose_trash_retention',
  ClaimShareLink = 'claim_share_link',
  CheckEtebaseServerUrl = 'check_etebase_server_url',
  CheckCoordinatedUpdate = 'check_coordinated_update',
  InstallCoordinatedUpdate = 'install_coordinated_update',
  CreateCollection = 'create_collection',
  CreateNote = 'create_note',
  CreateShareLink = 'create_share_link',
  CreateProfile = 'create_profile',
  CustomDictionaryAdd = 'custom_dictionary_add',
  CustomDictionaryList = 'custom_dictionary_list',
  CustomDictionaryRemove = 'custom_dictionary_remove',
  DeclineShare = 'decline_share',
  DeleteCollection = 'delete_collection',
  DeleteProfile = 'delete_profile',
  DeleteSignature = 'delete_signature',
  DrawingCancelLiveInk = 'drawing_cancel_live_ink',
  DrawingEnterImmersiveInkMode = 'drawing_enter_immersive_ink_mode',
  DrawingExitImmersiveInkMode = 'drawing_exit_immersive_ink_mode',
  DrawingHideLiveInkOverlay = 'drawing_hide_live_ink_overlay',
  DrawingSaveInkState = 'drawing_save_ink_state',
  DrawingSetControlBounds = 'drawing_set_control_bounds',
  DrawingSetDocumentBounds = 'drawing_set_document_bounds',
  DrawingSetLiveInkFingerDrawing = 'drawing_set_live_ink_finger_drawing',
  DrawingSetLiveInkStyle = 'drawing_set_live_ink_style',
  DrawingShowLiveInkOverlay = 'drawing_show_live_ink_overlay',
  E2eCreateStandaloneCollectionInvite = 'e2e_create_standalone_collection_invite',
  EmptyTrash = 'empty_trash',
  EtebaseLogin = 'etebase_login',
  EtebaseLogout = 'etebase_logout',
  EtebaseSession = 'etebase_session',
  ExportAbort = 'export_abort',
  ExportAssetTypes = 'export_asset_types',
  ExportBegin = 'export_begin',
  ExportCopyAsset = 'export_copy_asset',
  ExportFinish = 'export_finish',
  ExportWrite = 'export_write',
  BringInsertedAssets = 'bring_inserted_assets',
  FetchDrawingAsset = 'fetch_drawing_asset',
  FetchAssetBytes = 'fetch_asset_bytes',
  UploadAssetBytes = 'upload_asset_bytes',
  ImportPdfNoteBytes = 'import_pdf_note_bytes',
  GetCloseToTray = 'get_close_to_tray',
  GetCollectionShareState = 'get_collection_share_state',
  GetCustomWindowDecorations = 'get_custom_window_decorations',
  GetWorkerBrowserOptions = 'get_worker_browser_options',
  GetVaultWindowState = 'get_vault_window_state',
  OpenProfileWindow = 'open_profile_window',
  GetPickerVaults = 'get_picker_vaults',
  OpenPickerVault = 'open_picker_vault',
  OpenStickyNote = 'open_sticky_note',
  SetStickyNoteFilled = 'set_sticky_note_filled',
  ConvertStickyNote = 'convert_sticky_note',
  VaultWorkerReady = 'vault_worker_ready',
  VaultWorkerFailed = 'vault_worker_failed',
  VaultWindowCloseReady = 'vault_window_close_ready',
  VaultWindowCloseAck = 'vault_window_close_ack',
  GetDesktopLanguage = 'get_desktop_language',
  GetDesktopThemeMode = 'get_desktop_theme_mode',
  GetHotkeyDisplay = 'get_hotkey_display',
  GetStartInTray = 'get_start_in_tray',
  GetStartOnLogin = 'get_start_on_login',
  GetTrayIcon = 'get_tray_icon',
  ImportBegin = 'import_begin',
  InitializeUiSettings = 'initialize_ui_settings',
  ImportCleanup = 'import_cleanup',
  ImportMerge = 'import_merge',
  ImportPdfNote = 'import_pdf_note',
  ImportInkPdfNote = 'import_ink_pdf_note',
  InkActiveRecognizer = 'ink_active_recognizer',
  InkRecognizedText = 'ink_recognized_text',
  InkRecognizerDisabled = 'ink_recognizer_disabled',
  InkRecognizerEnabled = 'ink_recognizer_enabled',
  InkRemoveRecognizedText = 'ink_remove_recognized_text',
  InkSetActiveRecognizer = 'ink_set_active_recognizer',
  InkSetRecognizedText = 'ink_set_recognized_text',
  InkSubject = 'ink_subject',
  NoteDataCarried = 'note_data_carried',
  NoteDataIndex = 'note_data_index',
  NoteDataLookup = 'note_data_lookup',
  NoteDataRemove = 'note_data_remove',
  NoteDataSubject = 'note_data_subject',
  NoteDataWrite = 'note_data_write',
  PdfPageText = 'pdf_page_text',
  ImportRestore = 'import_restore',
  InviteCollection = 'invite_collection',
  InstallSource = 'install_source',
  LatestRelease = 'latest_release',
  TextCheckerCheck = 'text_checker_check',
  TextCheckerTestConnection = 'text_checker_test_connection',
  LeaveSharedCollection = 'leave_shared_collection',
  ListCollectionMembers = 'list_collection_members',
  ListCollections = 'list_collections',
  ListIncomingShares = 'list_incoming_shares',
  ListNoteVersions = 'list_note_versions',
  ListNotes = 'list_notes',
  ListNoteLinks = 'list_note_links',
  DeletedNotesAmong = 'deleted_notes_among',
  ListShareLinks = 'list_share_links',
  ListProfiles = 'list_profiles',
  SaveVaultSummary = 'save_vault_summary',
  VaultSummaries = 'vault_summaries',
  ListSignatures = 'list_signatures',
  LoadNote = 'load_note',
  LoadTree = 'load_tree',
  LoadUiSettings = 'load_ui_settings',
  ListApiTokens = 'list_api_tokens',
  CreateApiToken = 'create_api_token',
  RevokeApiToken = 'revoke_api_token',
  LocalApiAnswers = 'local_api_answers',
  LoadNoteVersion = 'load_note_version',
  MoveMany = 'move_many',
  PatchUiSetting = 'patch_ui_setting',
  NoteRoomInfo = 'note_room_info',
  NoteRoomTicket = 'note_room_ticket',
  NoteContentStats = 'note_content_stats',
  NotesExportPickDir = 'notes_export_pick_dir',
  NotesImportCancel = 'notes_import_cancel',
  NotesImportRunning = 'notes_import_running',
  NotesImportDetect = 'notes_import_detect',
  NotesImportPickFile = 'notes_import_pick_file',
  NotesImportPickFolder = 'notes_import_pick_folder',
  NotesImportRun = 'notes_import_run',
  OpenDataFolder = 'open_data_folder',
  OpenFolder = 'open_folder',
  OpenLogFolder = 'open_log_folder',
  PdfNoteNeedsText = 'pdf_note_needs_text',
  PdfNotesMissingText = 'pdf_notes_missing_text',
  PluginEventsPending = 'plugin_events_pending',
  PluginEventsCommit = 'plugin_events_commit',
  PluginEventsForget = 'plugin_events_forget',
  PluginJobsCancelAll = 'plugin_jobs_cancel_all',
  PluginJobsCheckRequest = 'plugin_jobs_check_request',
  PluginJobsClaim = 'plugin_jobs_claim',
  PluginJobsCounts = 'plugin_jobs_counts',
  PluginJobsDismiss = 'plugin_jobs_dismiss',
  PluginJobsFail = 'plugin_jobs_fail',
  PluginJobsFailures = 'plugin_jobs_failures',
  PluginJobsFinish = 'plugin_jobs_finish',
  PluginJobsForget = 'plugin_jobs_forget',
  PluginJobsIsRunning = 'plugin_jobs_is_running',
  PluginJobsQueue = 'plugin_jobs_queue',
  PluginJobsReady = 'plugin_jobs_ready',
  PluginJobsRecover = 'plugin_jobs_recover',
  PluginJobsRelease = 'plugin_jobs_release',
  PluginJobsRetry = 'plugin_jobs_retry',
  PluginJobsRetryLater = 'plugin_jobs_retry_later',
  PluginsApprove = 'plugins_approve',
  PluginsArtifactsStatus = 'plugins_artifacts_status',
  PluginsDisable = 'plugins_disable',
  PluginsDiscover = 'plugins_discover',
  PluginsDownloadArtifact = 'plugins_download_artifact',
  PluginsEnable = 'plugins_enable',
  PluginsGet = 'plugins_get',
  PluginsList = 'plugins_list',
  PluginsNativeServiceStatus = 'plugins_native_service_status',
  PluginsNativeToolStatus = 'plugins_native_tool_status',
  PluginsPreviewStart = 'plugins_preview_start',
  PluginsPreviewStop = 'plugins_preview_stop',
  PluginsPreviewUpdate = 'plugins_preview_update',
  PluginsRemove = 'plugins_remove',
  PluginsInstall = 'plugins_install',
  PluginsReadArtifact = 'plugins_read_artifact',
  PluginsReadFile = 'plugins_read_file',
  PluginsRunNativeTool = 'plugins_run_native_tool',
  PluginsRunScript = 'plugins_run_script',
  PluginsSetLoadError = 'plugins_set_load_error',
  PluginsSettingsAll = 'plugins_settings_all',
  PluginsSettingsRemove = 'plugins_settings_remove',
  OpenShareLink = 'open_share_link',
  OwnKeyFingerprint = 'own_key_fingerprint',
  PluginsSettingsSet = 'plugins_settings_set',
  PruneNoteVersions = 'prune_note_versions',
  PurgeCorruptRemoteNote = 'purge_corrupt_remote_note',
  PurgeMany = 'purge_many',
  PurgeNote = 'purge_note',
  RemoveCollectionMember = 'remove_collection_member',
  RevokeShareLink = 'revoke_share_link',
  RenameProfile = 'rename_profile',
  RestartApp = 'restart_app',
  OpenExternalUrl = 'open_external_url',
  RestoreMany = 'restore_many',
  RestoreNote = 'restore_note',
  SaveNote = 'save_note',
  SaveNoteBytes = 'save_note_bytes',
  SaveSignature = 'save_signature',
  SearchNotes = 'search_notes',
  SetCloseToTray = 'set_close_to_tray',
  SetCollectionMemberAccess = 'set_collection_member_access',
  SetCustomWindowDecorations = 'set_custom_window_decorations',
  SetDesktopLanguage = 'set_desktop_language',
  SetDesktopThemeMode = 'set_desktop_theme_mode',
  SetHotkeyDisplays = 'set_hotkey_displays',
  SetNoteFavourite = 'set_note_favourite',
  SetPdfText = 'set_pdf_text',
  SetStartInTray = 'set_start_in_tray',
  SetStartOnLogin = 'set_start_on_login',
  SetTrayIcon = 'set_tray_icon',
  SetSyncSchedule = 'set_sync_schedule',
  SetTrashRetention = 'set_trash_retention',
  SettleTrashRetention = 'settle_trash_retention',
  SpellcheckAvailableDictionaries = 'spellcheck_available_dictionaries',
  SpellcheckInstallDictionary = 'spellcheck_install_dictionary',
  SpellcheckInstalledDictionaries = 'spellcheck_installed_dictionaries',
  SpellcheckRemoveDictionary = 'spellcheck_remove_dictionary',
  SpellcheckSuggest = 'spellcheck_suggest',
  SpellcheckUnknownWords = 'spellcheck_unknown_words',
  SpellcheckWordChars = 'spellcheck_word_chars',
  SpellcheckReleaseDictionaries = 'spellcheck_release_dictionaries',
  StopSharingCollection = 'stop_sharing_collection',
  SweepTrashRetention = 'sweep_trash_retention',
  SweepUnreferencedMarkdownAssets = 'sweep_unreferenced_markdown_assets',
  SwitchProfile = 'switch_profile',
  SyncGlobalShortcuts = 'sync_global_shortcuts',
  GetGlobalShortcutStatus = 'get_global_shortcut_status',
  QuarantineFindReadable = 'quarantine_find_readable',
  QuarantineList = 'quarantine_list',
  QuarantineRestore = 'quarantine_restore',
  SyncNow = 'sync_now',
  SyncOnReturn = 'sync_on_return',
  SyncOnLeave = 'sync_on_leave',
  TakeCreatedNotes = 'take_created_notes',
  TakeUndoHistory = 'take_undo_history',
  RetainUndoHistory = 'retain_undo_history',
  TakePendingInviteLink = 'take_pending_invite_link',
  TrashCounts = 'trash_counts',
  TrashMany = 'trash_many',
  TrashNote = 'trash_note',
  ConvertNote = 'convert_note',
  UpdateCollection = 'update_collection',
  UploadDrawingAsset = 'upload_drawing_asset',
  UserKeyInfo = 'user_key_info'
}

export type IpcValidator<T> = (value: unknown) => T;

export function isTauri(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

/**
 * Call a Tauri command. A command that writes storage waits for the vault
 * access gate first (see `storage/command-access.ts`). Every Tauri call in the
 * app goes through here; ESLint rejects importing `invoke` anywhere else.
 */
export async function invokeTauri<T>(
  command: TauriCommandName,
  args?: Parameters<typeof tauriInvoke>[1]
): Promise<T> {
  const writes = commandWrites(command, args);
  if (writes) {
    await requireVaultAccess(command);
    // A running import holds the write lock; this would fail at once.
    await whenNoImportRuns();
  }
  try {
    return await tauriInvoke<T>(command, args);
  } catch (error) {
    // Another window began an import before this one heard of it. SQLite
    // refused the write before running it, so it waits for the import to
    // end and goes again.
    if (!writes || !isLockedError(error) || !(await appIsImporting()))
      throw error;
    noteImportRunning();
    await whenNoImportRuns();
    return tauriInvoke<T>(command, args);
  }
}

function isLockedError(error: unknown): boolean {
  const message =
    typeof error === 'string'
      ? error
      : ((error as { message?: unknown } | null)?.message ?? '');
  return typeof message === 'string' && message.includes('database is locked');
}

async function appIsImporting(): Promise<boolean> {
  try {
    return (await tauriInvoke<boolean>('notes_import_running')) === true;
  } catch {
    return false;
  }
}

/**
 * Send file bytes without expanding them into a JSON number array: a
 * four-byte little-endian metadata length, JSON metadata, then the bytes.
 * Rust decodes it with `assets::binary::decode`. Android's bridge still
 * turns all of it into JSON.
 */
export async function invokeFile<T>(
  command: TauriCommandName,
  input: Record<string, unknown>,
  bytes: Uint8Array
): Promise<T> {
  const metadata = new TextEncoder().encode(JSON.stringify(input));
  const payload = new Uint8Array(4 + metadata.length + bytes.length);
  new DataView(payload.buffer).setUint32(0, metadata.length, true);
  payload.set(metadata, 4);
  payload.set(bytes, 4 + metadata.length);
  return invokeTauri<T>(command, payload);
}

/** The commands a browser sends to the server that hosts it. Kept here, so
 *  that a plain browser build does not load the sharing module up front. */
function isSharingCommand(command: TauriCommandName): boolean {
  return [
    TauriCommandName.ListIncomingShares,
    TauriCommandName.AcceptShare,
    TauriCommandName.DeclineShare,
    TauriCommandName.LeaveSharedCollection,
    TauriCommandName.StopSharingCollection,
    TauriCommandName.ListCollectionMembers,
    TauriCommandName.SetCollectionMemberAccess,
    TauriCommandName.RemoveCollectionMember,
    TauriCommandName.GetCollectionShareState,
    TauriCommandName.InviteCollection,
    TauriCommandName.CreateShareLink,
    TauriCommandName.ListShareLinks,
    TauriCommandName.RevokeShareLink,
    TauriCommandName.OpenShareLink,
    TauriCommandName.ClaimShareLink,
    TauriCommandName.UserKeyInfo,
    TauriCommandName.OwnKeyFingerprint
  ].includes(command);
}

/** `file` holds the bytes of a request that stores a file. Only the browser
 *  vault takes them this way; the app gets them through `invokeFile`. */
export async function invokeOrFallback<T>(
  command: TauriCommandName,
  args: Record<string, unknown> | undefined,
  fallback: () => T | Promise<T>,
  validate: IpcValidator<T>,
  file?: Blob
): Promise<T> {
  if (!isTauri()) {
    if (browserStorageEnabled() && isSharingCommand(command)) {
      const { invokeSharing } = await import('../browser/sharing');
      return validate(await invokeSharing(command, args, fallback));
    }
    if (browserStorageEnabled() && isBrowserCommand(command)) {
      // The browser vault applies the write gate itself, for callers that
      // reach it directly too.
      const { invokeBrowser } = await import('../browser/vault');
      return validate(
        await (file
          ? invokeBrowser(command, args, file)
          : invokeBrowser(command, args))
      );
    }
    if (commandWrites(command, args)) {
      await requireVaultAccess(command);
      await whenNoImportRuns();
    }
    return await fallback();
  }
  return validate(await invokeTauri<unknown>(command, args));
}

export function assertRecord(
  value: unknown,
  context: string
): Record<string, unknown> {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) {
    throw new Error(`${context} must be an object`);
  }
  return value as Record<string, unknown>;
}

export function assertString(value: unknown, context: string): string {
  if (typeof value !== 'string') throw new Error(`${context} must be a string`);
  return value;
}

export function assertNumber(value: unknown, context: string): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) {
    throw new Error(`${context} must be a finite number`);
  }
  return value;
}

export function assertBoolean(value: unknown, context: string): boolean {
  if (typeof value !== 'boolean') {
    throw new Error(`${context} must be a boolean`);
  }
  return value;
}

export function assertVoid(value: unknown, context: string): void {
  if (value !== null && value !== undefined) {
    throw new Error(`${context} must not return a value`);
  }
}

export function assertStringArray(value: unknown, context: string): string[] {
  if (!Array.isArray(value)) throw new Error(`${context} must be an array`);
  return value.map((item, index) => assertString(item, `${context}[${index}]`));
}

export function assertNumberArray(value: unknown, context: string): number[] {
  if (!Array.isArray(value)) throw new Error(`${context} must be an array`);
  // A large note's bytes: no work per item beyond the check itself.
  for (let i = 0; i < value.length; i++) {
    if (!Number.isFinite(value[i])) assertNumber(value[i], `${context}[${i}]`);
  }
  return value as number[];
}

export function optionalString(value: unknown, context: string): string | null {
  if (value === null || value === undefined) return null;
  return assertString(value, context);
}
