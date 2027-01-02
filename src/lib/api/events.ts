import {
  emit as tauriEmit,
  emitTo as tauriEmitTo,
  listen as tauriListen
} from '@tauri-apps/api/event';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';

import type { SyncReport } from './sync';
import { isTauri, type CommandError } from './core';
const browserEvents = new EventTarget();

export enum TauriEventName {
  ApiChanged = 'api-changed',
  CaptureFailed = 'capture-failed',
  CustomWindowDecorationsChanged = 'custom-window-decorations-changed',
  DesktopSettingsChanged = 'desktop-settings-changed',
  EnvironmentQuitFailed = 'environment-quit-failed',
  FullscreenNote = 'fullscreen-note',
  ImportProgress = 'import-progress',
  IndexStale = 'index-stale',
  InvitationsChanged = 'invitations-changed',
  InviteLinkOpened = 'invite-link-opened',
  NativeMenuCommand = 'native-menu-command',
  NoteDataChanged = 'note-data-changed',
  NoteSummaryChanged = 'note-summary-changed',
  NoteWindowRequested = 'note-window-requested',
  OnboardingChanged = 'onboarding-changed',
  PluginJobsChanged = 'plugin-jobs-changed',
  PluginsChanged = 'plugins-changed',
  SessionEnded = 'session-ended',
  ShowApp = 'show-app',
  SignaturesChanged = 'signatures-changed',
  SyncCompleted = 'sync-completed',
  SyncFailed = 'sync-failed',
  SyncIncompatible = 'sync-incompatible',
  SyncRunning = 'sync-running',
  SyncUnreachable = 'sync-unreachable',
  TrayNoteCreated = 'tray-note-created',
  TreeChanged = 'tree-changed',
  TreePulled = 'tree-pulled',
  UiSettingsChanged = 'ui-settings-changed',
  UpdateFailed = 'update-failed',
  VaultWorkerClose = 'vault-worker-close'
}

export type TauriEventKey = `${TauriEventName}`;

/**
 * `TauriEventName.SyncCompleted` fires from Rust at the end of every `sync_now` —
 * including no-op syncs — so subscribers can refresh stale views.
 *
 *   notes_pulled_ids  — yrs_state changed; open NoteEditor /
 *                       FreeformNoteEditor merge via Y.applyUpdate
 *                       (CRDT-safe, never overwrites local edits)
 *   assets_pulled_ids — asset bytes inserted or updated; open editors
 *                       evict matching blob URLs from AssetBridge and
 *                       kick matching image views so they re-resolve
 *   tree_changed      — something the file tree shows changed
 *
 *   limits            — the spaces the server took nothing new for,
 *                       because a limit of the plan that pays for them
 *                       was reached. Empty when everything went up.
 *   formats           — the spaces left alone or not pushed to because
 *                       of their format. Empty when every space synced.
 *   notes_replaced    — notes moved where this device cannot follow, or gone
 *                       with a shared folder, that held unsent changes,
 *                       kept as copies with new ids. A tab on the old id
 *                       carries on in the copy.
 *
 * Keep this enum in sync with Rust's `app_events::AppEvent`.
 */
export interface SyncCompletedPayload {
  report: SyncReport;
  notes_pulled_ids: string[];
  assets_pulled_ids: string[];
  tree_changed: boolean;
  limits?: SyncLimitReached[];
  formats?: SyncFormatHold[];
  notes_replaced?: NoteReplaced[];
}

/** Why a note window opened on its own, shown in it as a notice. */
export type NoteWindowNotice = 'note-copied' | 'note-in-trash';

/** A note a sync replaced with a copy. Mirrors `sync::claim::NoteReplaced`. */
export interface NoteReplaced {
  old_id: string;
  new_id: string;
}

/**
 * A space this sync did not push to because of its format. Mirrors
 * `sync::format::FormatHold`.
 */
export interface SyncFormatHold {
  /** `app_too_old`: a newer app upgraded the space, and this one leaves it
   *  alone. `waiting_for_owner`: the space is older, and only its owner's
   *  app can upgrade it. */
  reason: 'app_too_old' | 'waiting_for_owner';
  /** The shared folder's root. Null for the vault. */
  folder_id: string | null;
  folder_name: string | null;
  owner: string | null;
}

/**
 * A space the server took nothing new for, and the limit that stopped it.
 * Mirrors `sync::limits::LimitReached`.
 */
export interface SyncLimitReached {
  /** The server's word for the limit: `storage_full`, `item_too_large` or
   *  `plan_lapsed`, or `too_large_for_server` for a body past the server's
   *  or a proxy's limit. */
  reason: string;
  /** The shared folder's root. Null for the vault. */
  folder_id: string | null;
  folder_name: string | null;
  /** Whose plan the limit belongs to, when it is someone else's. */
  owner: string | null;
}

export type TauriEvents = {
  /**
   * A program changed the tree over the local API, and the content of these
   * notes. Open editors merge them as after a sync. Mirrors
   * `app_events::AppEvent::ApiChanged`.
   */
  'api-changed': string[];
  'capture-failed': { message: string };
  'environment-quit-failed': { message: string };
  'update-failed': { message: string };
  'fullscreen-note': { noteId: string; title: string };
  'custom-window-decorations-changed': boolean;
  'native-menu-command': unknown;
  'sync-completed': SyncCompletedPayload;
  /**
   * A sync on the schedule failed and no other event says why. Mirrors
   * `app_events::AppEvent::SyncFailed`.
   */
  'sync-failed': CommandError;
  /**
   * Fired from Rust when the pre-sync reachability probe fails — the
   * active vault's server didn't answer. The notification bridge turns
   * this into a single "can't reach your sync server" notification.
   * Mirrors `app_events::AppEvent::SyncUnreachable`.
   */
  'sync-unreachable': { server_url: string; detail: string };
  /**
   * Fired from Rust when a sync stopped before it sent anything because the
   * server is on another protocol level: `server_protocol_too_old` or
   * `server_protocol_too_new`. Mirrors `app_events::AppEvent::SyncIncompatible`.
   */
  'sync-incompatible': { server_url: string; reason: string };
  /**
   * Progress of a running vault import. Emitted from Rust at most a few times
   * a second — the run is batched, not per-note, precisely so a fast import
   * can't flood this channel. Mirrors `app_events::AppEvent::ImportProgress`.
   */
  'import-progress': { phase: string; done: number; total: number };
  /**
   * Recognized text was written to these notes, or removed from all of them
   * (empty), so their cached search text must be rebuilt. Mirrors
   * `app_events::AppEvent::IndexStale`.
   */
  'index-stale': string[];
  /**
   * A plugin stored data on these notes. Such a write leaves `modified`
   * alone, so the note details listen for this instead. Mirrors
   * `app_events::AppEvent::NoteDataChanged`.
   */
  'note-data-changed': string[];
  /** A plugin's background jobs changed. Carries its id. */
  'plugin-jobs-changed': string;
  /**
   * Fired from Rust when the server says an invitation to or from this
   * account appeared or went away. The notification center lists the
   * waiting invitations again, so a folder someone just shared shows up
   * without a restart. Mirrors `app_events::AppEvent::InvitationsChanged`.
   */
  'invitations-changed': null;
  /**
   * Fired from Rust when the operating system handed the app an invite
   * link: someone clicked one outside the app. It carries nothing. The
   * window fetches the link with `takePendingInviteLink`, which hands it
   * out once. Mirrors `app_events::AppEvent::InviteLinkOpened`.
   */
  'invite-link-opened': null;
  /**
   * Fired from Rust when the server has ended this device's session and
   * the device has signed itself out: it was signed out from another
   * device, the password changed, or the account was closed. The notes
   * stay. Mirrors `app_events::AppEvent::SessionEnded`.
   */
  'session-ended': { username: string; server_url: string };
  'tray-note-created': { note_id: string };
  'show-app': null;
  /**
   * Fired by a window whenever it changes the reusable signature library
   * (add/delete). Separate note windows are separate JS contexts, so the
   * in-process store can't reach them; every window listens and re-reads the
   * (already-persisted) library when this fires. See stores/signatures.svelte.
   */
  'signatures-changed': null;
  /**
   * Fired by a window after it renamed a note or saved its body. Note
   * windows keep their own copy of the tree, so the others patch the
   * note's title and `modified` stamp from this. See stores/tree.svelte.
   */
  'note-summary-changed': { id: string; title?: string; modified: string };
  /** `window` changed the tree in a way `note-summary-changed` does not say. */
  'tree-changed': { window: number };
  /**
   * `true`: a running sync brought folders or notes and more may come. Sent
   * many times in a long pull. `false`: rows are out of their place until
   * the next `true` or the end. Mirrors `app_events::AppEvent::TreePulled`.
   */
  'tree-pulled': boolean;
  /**
   * A sync started, or ended one way or the other. The end comes after
   * whatever says how it went. In a browser syncs can overlap: each says its
   * start, and the last one the end for all. Mirrors
   * `app_events::AppEvent::SyncRunning`.
   */
  'sync-running': boolean;
  /**
   * Sent by a note window to the main window when something in it asks for
   * another note. Only the main window knows every tab and window a note is
   * open in, so it decides where the note opens. See `requestNoteWindow`.
   */
  'note-window-requested': { noteId: string; notice?: NoteWindowNotice };
  'plugins-changed': null;
  'ui-settings-changed': null;
  'desktop-settings-changed': null;
  'onboarding-changed': null;
  'vault-worker-close': {
    id: string;
    phase: 'waiting' | 'prepare' | 'cancel';
    /** `unload`: the worker frees a window that has been hidden for long. */
    reason?: 'background' | 'recovery' | 'unload';
  };
};

export function emit<K extends keyof TauriEvents>(
  event: K,
  payload: TauriEvents[K]
) {
  if (isTauri()) return tauriEmit(event, payload);
  browserEvents.dispatchEvent(new CustomEvent(event, { detail: payload }));
  return Promise.resolve();
}

/** Send an event to one window, by its label. */
export function emitTo<K extends keyof TauriEvents>(
  target: string,
  event: K,
  payload: TauriEvents[K]
) {
  if (isTauri()) return tauriEmitTo(target, event, payload);
  browserEvents.dispatchEvent(new CustomEvent(event, { detail: payload }));
  return Promise.resolve();
}

export function listen<K extends keyof TauriEvents>(
  event: K,
  handler: (payload: TauriEvents[K]) => void,
  options: {
    /**
     * Only events sent to this window or to every window. Tauri hands a
     * plain listener the events sent to other windows as well.
     */
    thisWindow?: boolean;
  } = {}
) {
  if (isTauri()) {
    const callback = (e: { payload: unknown }) =>
      handler(e.payload as TauriEvents[K]);
    return options.thisWindow
      ? tauriListen(event, callback, {
          target: getCurrentWebviewWindow().label
        })
      : tauriListen(event, callback);
  }
  const listener = (e: Event) =>
    handler((e as CustomEvent<TauriEvents[K]>).detail);
  browserEvents.addEventListener(event, listener);
  return Promise.resolve(() =>
    browserEvents.removeEventListener(event, listener)
  );
}
