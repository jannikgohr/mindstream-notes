/**
 * Sync events → notification bridge.
 *
 * Rust runs a reachability probe before every sync (manual + scheduled)
 * and, on a transport failure, emits `sync-unreachable` instead of
 * fanning out into a storm of failing requests. This module turns that
 * signal into a single "can't reach your sync server" notification, and
 * clears it again on the next successful `sync-completed`.
 *
 * Its button retries with a manual sync, so the user can dismiss-by-fixing
 * (reconnect VPN / network, then try again). A successful retry emits
 * `sync-completed`, which clears it; a failed one re-emits
 * `sync-unreachable`, which just refreshes it in place.
 */

import { untrack } from 'svelte';
import { knownRefusal } from '$lib/account/refusal';
import { authSession, refreshAuthSession } from '$lib/api/auth.svelte';
import { isTauri } from '$lib/api/core';
import { browserStorageEnabled } from '$lib/browser/commands';
import { listen, TauriEventName } from '$lib/api/events';
import type { SyncFormatHold, SyncLimitReached } from '$lib/api/events';
import { syncNow } from '$lib/api/sync';
import { describeStorageFailure } from '$lib/notes/storage-failure';
import { isMobile } from '$lib/platform';
import {
  tUi,
  tUiCount,
  tUiFormat,
  type UiKey
} from '$lib/settings/i18n.svelte';
import {
  closeSettings,
  getSettingValue,
  openSettings,
  resetSettingValue,
  setSettingValue,
  settings
} from '$lib/settings/store.svelte';
import { requestShowFolder } from '$lib/stores/show-folder-intent';
import { shortName } from '$lib/utils';
import {
  clearNotificationsByKind,
  notificationState,
  removeNotification,
  upsertNotification
} from './store.svelte';
import type { AppNotification } from './types';

type NoticeAction = Pick<
  AppNotification,
  'action' | 'onOpen' | 'retry' | 'opensAccount' | 'folderId'
>;

const openAccount = (action: string): NoticeAction => ({
  action,
  opensAccount: true,
  onOpen: () => openSettings('account')
});

const showFolder = (folderId: string): NoticeAction => ({
  action: tUi('notifications.action.showFolder'),
  folderId,
  onOpen: () => {
    closeSettings();
    requestShowFolder(folderId);
  }
});

/** A browser runs the app its server hands out, and updates with it. */
const checkForUpdates = (): NoticeAction | null =>
  isTauri() && !isMobile()
    ? {
        action: tUi('notifications.action.checkForUpdates'),
        onOpen: async () => {
          const { checkForUpdatesInteractively } = await import('$lib/updater');
          await checkForUpdatesInteractively();
        }
      }
    : null;

const SYNC_OFFLINE_KIND = 'sync-offline' as const;
/** Stable id so repeated probes refresh one notification, not stack. */
const SYNC_OFFLINE_ID = 'sync:offline';

/**
 * Surface (or refresh) the "server unreachable" notification for
 * `serverUrl`. Idempotent — the stable id means a second failing probe
 * updates the existing entry rather than adding another.
 */
export function reportServerUnreachable(
  serverUrl: string,
  detail: string
): void {
  upsertNotification({
    id: SYNC_OFFLINE_ID,
    kind: SYNC_OFFLINE_KIND,
    widgetType: 'generic',
    createdAt: Date.now(),
    data: {
      title: tUi('notifications.sync.offline.title'),
      message: tUi('notifications.sync.offline.message').replace(
        '{server}',
        serverUrl
      )
    },
    problem: { cause: detail, at: Date.now() },
    action: tUi('retry'),
    retry: true,
    onOpen: async () => {
      // Retry: if the server is back, `sync-completed` clears this; if
      // it's still down, the preflight re-fires `sync-unreachable` and
      // the notification simply refreshes.
      try {
        await syncNow();
      } catch {
        /* still offline — leave the notification in place */
      }
    }
  });
}

/** Drop the offline notification (the server answered again). */
export function clearServerUnreachable(): void {
  clearNotificationsByKind(SYNC_OFFLINE_KIND);
}

const SYNC_FAILED_KIND = 'sync-failed' as const;
const SYNC_FAILED_ID = 'sync:failed';

/** Syncs on the schedule that failed since the last one that went through. */
let failedInARow = 0;

/**
 * A sync on the schedule failed, and no other notice here says why. One
 * failure alone says nothing: the next sync usually makes up for it. From
 * the second on, tell the user until a sync goes through.
 */
export function reportSyncFailed(error: unknown): void {
  failedInARow += 1;
  if (failedInARow >= 2) showSyncFailed(error);
}

function syncFailedShown() {
  return notificationState.items.find((item) => item.id === SYNC_FAILED_ID);
}

function showSyncFailed(error: unknown): void {
  clearServerUnreachable();
  const reason =
    knownRefusal(error) ??
    describeStorageFailure(error) ??
    tUi('notifications.sync.failed.unknown');
  upsertNotification({
    id: SYNC_FAILED_ID,
    kind: SYNC_FAILED_KIND,
    widgetType: 'generic',
    createdAt: syncFailedShown()?.createdAt ?? Date.now(),
    data: {
      title: tUi('notifications.sync.failed.title'),
      message: tUiFormat('notifications.sync.failed.message', { reason })
    },
    problem: { cause: error, at: Date.now() },
    action: tUi('retry'),
    retry: true,
    onOpen: async () => {
      try {
        await syncNow();
      } catch (err) {
        // Unless another notice took over, say why it failed this time.
        if (syncFailedShown()) showSyncFailed(err);
      }
    }
  });
}

function clearSyncFailed(): void {
  clearNotificationsByKind(SYNC_FAILED_KIND);
}

const SESSION_ENDED_KIND = 'session-ended' as const;
/** Stable id: a device is signed out once, however often it is told. */
const SESSION_ENDED_ID = 'sync:session-ended';

/**
 * Tell the user the server ended this device's session and the device has
 * signed itself out. It happens without them doing anything here, so
 * without a word the app would only look as if sync had stopped working.
 */
export function reportSessionEnded(serverUrl: string): void {
  upsertNotification({
    id: SESSION_ENDED_ID,
    kind: SESSION_ENDED_KIND,
    widgetType: 'generic',
    createdAt: Date.now(),
    data: {
      title: tUi('notifications.sync.signedOut.title'),
      message: tUi('notifications.sync.signedOut.message').replace(
        '{server}',
        serverUrl
      )
    },
    ...openAccount(tUi('notifications.action.signIn'))
  });
}

/** Drop the signed-out notification (the device is syncing again). */
export function clearSessionEnded(): void {
  clearNotificationsByKind(SESSION_ENDED_KIND);
}

/** The server that ended the session of this vault, while nobody has signed
 *  in again. The notice comes back from it after a restart. */
const ENDED_SESSION_SETTING = 'account.endedSession';

function rememberEndedSession(serverUrl: string): void {
  if ((getSettingValue(ENDED_SESSION_SETTING) ?? '') === serverUrl) return;
  void setSettingValue(ENDED_SESSION_SETTING, serverUrl).catch((err) =>
    console.warn('[sync-status] could not remember the ended session', err)
  );
}

/** Bring the notices in line with who is signed in. Runs in an effect. */
export function followSession(): void {
  if (!authSession.known) return;
  if (authSession.current !== null) {
    // Untracked: a write that fails puts the old value back, which would run
    // this again, and that would write again.
    untrack(() => {
      clearSessionEnded();
      rememberEndedSession('');
    });
    return;
  }
  const ended = getSettingValue(ENDED_SESSION_SETTING);
  const localOnly = getSettingValue('account.serverType') === 'local-only';
  untrack(() => {
    dropAccountNotices();
    if (localOnly) clearSessionEnded();
    else if (typeof ended === 'string' && ended) reportSessionEnded(ended);
  });
}

/** One setting for each shared folder this account lost while notes in it had
 *  unsent changes, until the user has dismissed its notice. Rust writes it in
 *  the app, where no window may be open, see `ui_settings.rs`. */
export const LOST_FOLDER_SETTING = 'sync.lostFolder.';

interface LostFolder {
  name: string;
  /** How many of its notes went to the trash. */
  notes: number;
  at: number;
}

/** Show a notice for each folder that was lost. Runs in an effect. */
export function followLostFolders(): void {
  const lost = Object.entries(settings.values).filter(([id]) =>
    id.startsWith(LOST_FOLDER_SETTING)
  ) as [string, LostFolder][];
  const notices = lost.map(([id, { name, notes, at }]): AppNotification => {
    const folder = folderWord(name || null);
    return {
      id,
      kind: 'folder-lost',
      widgetType: 'generic',
      createdAt: at,
      data: {
        title: tUiFormat('notifications.sync.folderLost.title', { folder }),
        message: tUiCount('notifications.sync.folderLost', notes, { folder })
      },
      onDismiss: () => resetSettingValue(id)
    };
  });
  untrack(() => {
    for (const { id, kind } of notificationState.items) {
      if (kind === 'folder-lost' && !notices.some((notice) => notice.id === id))
        removeNotification(id);
    }
    notices.forEach(upsertNotification);
  });
}

/** They were of an account this device no longer syncs. */
function dropAccountNotices(): void {
  failedInARow = 0;
  clearSyncFailed();
  clearServerUnreachable();
  clearSyncLimits();
  clearNotificationsByKind(SYNC_PROTOCOL_KIND);
  clearNotificationsByKind(SYNC_FORMAT_KIND);
}

const SYNC_LIMIT_KIND = 'sync-limit' as const;

/** The `ui` entries for each limit the server names. A limit this app has
 *  no sentence for gets the last one, which says no more than that there
 *  is one. */
type LimitSentence = `notifications.sync.limit.${
  | 'storageFull'
  | 'planLapsed'
  | 'itemTooLarge'
  | 'tooLargeForServer'
  | 'other'}`;
const LIMIT_SENTENCES: Record<string, LimitSentence> = {
  storage_full: 'notifications.sync.limit.storageFull',
  plan_lapsed: 'notifications.sync.limit.planLapsed',
  item_too_large: 'notifications.sync.limit.itemTooLarge',
  too_large_for_server: 'notifications.sync.limit.tooLargeForServer'
};
const OTHER_LIMIT: LimitSentence = 'notifications.sync.limit.other';

/** One notice for the account's own plan, whichever of its spaces ran into
 *  it, and one for each folder that runs on someone else's. */
function limitId(limit: SyncLimitReached): string {
  return limit.owner === null
    ? `sync:limit:own:${limit.reason}`
    : `sync:limit:${limit.folder_id ?? ''}:${limit.reason}`;
}

/**
 * Say which limits the last sync ran into, and take back what an earlier
 * sync said that no longer holds.
 *
 * Nothing is lost when a limit is reached: the changes stay on the device
 * and go up once there is room. But the app would look as if it synced, so
 * this says that it did not, and whose plan it is. In a shared folder that
 * is the owner's, and the person typing can only ask them.
 */
export function reportSyncLimits(limits: readonly SyncLimitReached[]): void {
  const current = new Set(limits.map(limitId));
  for (const item of notificationState.items) {
    if (item.kind === SYNC_LIMIT_KIND && !current.has(item.id)) {
      removeNotification(item.id);
    }
  }
  for (const limit of limits) {
    const id = limitId(limit);
    // A notice that is already up stays where it is, with its first time.
    // Every sync reports the limit again for as long as it holds.
    const shown = notificationState.items.find((item) => item.id === id);
    const base = LIMIT_SENTENCES[limit.reason] ?? OTHER_LIMIT;
    const data =
      limit.owner === null
        ? {
            title: tUi(`${base}.title`),
            message: tUi(`${base}.message`)
          }
        : {
            title: tUiFormat(`${base}.theirTitle`, limitWords(limit)),
            message: tUiFormat(`${base}.theirMessage`, limitWords(limit))
          };
    upsertNotification({
      id,
      kind: SYNC_LIMIT_KIND,
      widgetType: 'generic',
      createdAt: shown?.createdAt ?? Date.now(),
      data,
      ...(limit.owner !== null && limit.folder_id !== null
        ? showFolder(limit.folder_id)
        : openAccount(tUi('notifications.action.openAccount')))
    });
  }
}

function folderWord(name: string | null): string {
  return name === null
    ? tUi('notifications.sync.limit.unnamedFolder')
    : shortName(name);
}

function limitWords(limit: SyncLimitReached): Record<string, string> {
  return {
    owner: limit.owner ?? '',
    folder: folderWord(limit.folder_name)
  };
}

/** Drop every limit notice (the device signed out, or synced with room). */
export function clearSyncLimits(): void {
  clearNotificationsByKind(SYNC_LIMIT_KIND);
}

const SYNC_FORMAT_KIND = 'sync-format' as const;

function formatId(hold: SyncFormatHold): string {
  return `sync:format:${hold.folder_id ?? 'vault'}:${hold.reason}`;
}

function formatSentence(
  hold: SyncFormatHold
): `notifications.sync.format.${'waitingForOwner' | 'vaultTooNew' | 'folderTooNew'}` {
  if (hold.reason === 'waiting_for_owner') {
    return 'notifications.sync.format.waitingForOwner';
  }
  return hold.folder_id === null
    ? 'notifications.sync.format.vaultTooNew'
    : 'notifications.sync.format.folderTooNew';
}

/**
 * Say which spaces the last sync left alone or did not push to for their
 * format, and take back what no longer holds. A newer app upgraded a space
 * this one cannot read: update the app. A shared folder is older than this
 * app and only its owner can upgrade it: this device's changes wait.
 */
export function reportFormatHolds(holds: readonly SyncFormatHold[]): void {
  const current = new Set(holds.map(formatId));
  for (const item of notificationState.items) {
    if (item.kind === SYNC_FORMAT_KIND && !current.has(item.id)) {
      removeNotification(item.id);
    }
  }
  for (const hold of holds) {
    const id = formatId(hold);
    const shown = notificationState.items.find((item) => item.id === id);
    const base = formatSentence(hold);
    const words = {
      owner: hold.owner ?? '',
      folder: folderWord(hold.folder_name)
    };
    upsertNotification({
      id,
      kind: SYNC_FORMAT_KIND,
      widgetType: 'generic',
      createdAt: shown?.createdAt ?? Date.now(),
      data: {
        title: tUiFormat(`${base}.title`, words),
        message: tUiFormat(`${base}.message`, words)
      },
      ...(hold.folder_id === null ? {} : showFolder(hold.folder_id)),
      ...(hold.reason === 'waiting_for_owner' ? {} : checkForUpdates())
    });
  }
}

const SYNC_PROTOCOL_KIND = 'sync-protocol' as const;
const SYNC_PROTOCOL_ID = 'sync:protocol';

/** The sentence for each side that needs updating. The messages are the
 *  ones signing in shows for the same refusal. */
const PROTOCOL_SENTENCES: Record<string, { title: UiKey; message: UiKey }> = {
  server_protocol_too_old: {
    title: 'notifications.sync.protocol.serverTooOld.title',
    message: 'account.refusal.serverTooOld'
  },
  server_protocol_too_new: {
    title: 'notifications.sync.protocol.serverTooNew.title',
    message: 'account.refusal.serverTooNew'
  }
};

/**
 * Say that sync stopped because the server is on another protocol level
 * than this app. Nothing was sent to it. Every sync asks again, so the
 * notice goes with the first sync after the server or the app is updated.
 */
export function reportServerIncompatible(reason: string): void {
  const sentence = PROTOCOL_SENTENCES[reason];
  if (sentence === undefined) return;
  const shown = notificationState.items.find(
    (item) => item.id === SYNC_PROTOCOL_ID
  );
  upsertNotification({
    id: SYNC_PROTOCOL_ID,
    kind: SYNC_PROTOCOL_KIND,
    widgetType: 'generic',
    createdAt: shown?.createdAt ?? Date.now(),
    data: { title: tUi(sentence.title), message: tUi(sentence.message) },
    problem: { cause: reason, at: Date.now() },
    ...(reason === 'server_protocol_too_old'
      ? {
          action: tUi('retry'),
          retry: true,
          // The sync reports what it finds.
          onOpen: () =>
            syncNow().then(
              () => {},
              () => {}
            )
        }
      : checkForUpdates())
  });
}

/**
 * Wire the Rust sync reachability signals to the notification centre.
 * Installed once from the root layout. No-op (returns a noop teardown)
 * outside Tauri, where there's no Rust sync backend to listen to.
 */
export function installSyncStatusBridge(): () => void {
  if (!isTauri() && !browserStorageEnabled()) return () => {};
  const unlistenUnreachable = listen(
    TauriEventName.SyncUnreachable,
    (payload) => {
      clearSyncFailed();
      reportServerUnreachable(payload.server_url, payload.detail);
    }
  );
  const unlistenFailed = listen(TauriEventName.SyncFailed, (payload) => {
    reportSyncFailed(payload);
  });
  const unlistenIncompatible = listen(
    TauriEventName.SyncIncompatible,
    (payload) => {
      clearServerUnreachable();
      clearSyncFailed();
      reportServerIncompatible(payload.reason);
    }
  );
  const unlistenEnded = listen(TauriEventName.SessionEnded, (payload) => {
    dropAccountNotices();
    // "Signed in" no longer holds.
    clearNotificationsByKind('account');
    reportSessionEnded(payload.server_url);
    // The session is gone on the Rust side already. Have the UI catch up,
    // so the sign-in form shows and the sync schedule stops. Remembered only
    // then: `followSession` forgets it while somebody is signed in.
    void refreshAuthSession()
      // It may have joined a read from before the session ended.
      .then(() => (authSession.current ? refreshAuthSession() : undefined))
      .then(() => rememberEndedSession(payload.server_url));
  });
  const unlistenCompleted = listen(TauriEventName.SyncCompleted, (payload) => {
    failedInARow = 0;
    clearSyncFailed();
    clearServerUnreachable();
    // A sync that completed means someone signed in again.
    clearSessionEnded();
    clearNotificationsByKind(SYNC_PROTOCOL_KIND);
    reportSyncLimits(payload.limits ?? []);
    reportFormatHolds(payload.formats ?? []);
  });
  return () => {
    void unlistenUnreachable.then((unlisten) => unlisten());
    void unlistenFailed.then((unlisten) => unlisten());
    void unlistenIncompatible.then((unlisten) => unlisten());
    void unlistenEnded.then((unlisten) => unlisten());
    void unlistenCompleted.then((unlisten) => unlisten());
  };
}
