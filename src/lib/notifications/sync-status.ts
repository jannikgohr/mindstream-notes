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

import { knownRefusal } from '$lib/account/refusal';
import { refreshAuthSession } from '$lib/api/auth.svelte';
import { isTauri } from '$lib/api/core';
import { browserStorageEnabled } from '$lib/browser/commands';
import { listen, TauriEventName } from '$lib/api/events';
import type { SyncFormatHold, SyncLimitReached } from '$lib/api/events';
import { syncNow } from '$lib/api/sync';
import { describeStorageFailure } from '$lib/notes/storage-failure';
import { tUi, tUiFormat, type UiKey } from '$lib/settings/i18n.svelte';
import {
  clearNotificationsByKind,
  notificationState,
  removeNotification,
  upsertNotification
} from './store.svelte';

const SYNC_OFFLINE_KIND = 'sync-offline' as const;
/** Stable id so repeated probes refresh one notification, not stack. */
const SYNC_OFFLINE_ID = 'sync:offline';

/**
 * Surface (or refresh) the "server unreachable" notification for
 * `serverUrl`. Idempotent — the stable id means a second failing probe
 * updates the existing entry rather than adding another.
 */
export function reportServerUnreachable(serverUrl: string): void {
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
    action: tUi('notifications.action.tryAgain'),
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
    action: tUi('notifications.action.tryAgain'),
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
    }
  });
}

/** Drop the signed-out notification (the device is syncing again). */
export function clearSessionEnded(): void {
  clearNotificationsByKind(SESSION_ENDED_KIND);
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
      data
    });
  }
}

function limitWords(limit: SyncLimitReached): Record<string, string> {
  return {
    owner: limit.owner ?? '',
    folder: limit.folder_name ?? tUi('notifications.sync.limit.unnamedFolder')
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
      folder: hold.folder_name ?? tUi('notifications.sync.limit.unnamedFolder')
    };
    upsertNotification({
      id,
      kind: SYNC_FORMAT_KIND,
      widgetType: 'generic',
      createdAt: shown?.createdAt ?? Date.now(),
      data: {
        title: tUiFormat(`${base}.title`, words),
        message: tUiFormat(`${base}.message`, words)
      }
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
    data: { title: tUi(sentence.title), message: tUi(sentence.message) }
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
      reportServerUnreachable(payload.server_url);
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
    reportSessionEnded(payload.server_url);
    failedInARow = 0;
    clearSyncFailed();
    clearNotificationsByKind(SYNC_PROTOCOL_KIND);
    // The limits were those of an account this device no longer syncs.
    clearSyncLimits();
    clearNotificationsByKind(SYNC_FORMAT_KIND);
    // The session is gone on the Rust side already. Have the UI catch up,
    // so the sign-in form shows and the sync schedule stops.
    void refreshAuthSession();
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
