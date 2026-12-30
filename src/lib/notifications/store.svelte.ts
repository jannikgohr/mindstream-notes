import { isTauri } from '$lib/api/core';
import { browserStorageEnabled } from '$lib/browser/commands';
import { getSettingValue } from '$lib/settings/store.svelte';
import { readAppStorage, writeAppStorage } from '$lib/storage/app-storage';
import type { AppNotification, NotificationKind } from './types';
import type { AvailableUpdate } from '$lib/updater';

const UPDATE_RESCAN_INTERVAL_MS = 60 * 60 * 1000;
/** The id of the last update offer the user dismissed. */
const DISMISSED_UPDATE_KEY = 'mindstream:dismissed-update:v1';

interface NotificationState {
  items: AppNotification[];
  updateScanPending: boolean;
}

export const notificationState = $state<NotificationState>({
  items: [],
  updateScanPending: false
});

let checkedForUpdatesThisSession = false;

export function upsertNotification(notification: AppNotification): void {
  const index = notificationState.items.findIndex(
    (item) => item.id === notification.id
  );
  if (index >= 0) {
    const before = notificationState.items[index];
    const grew =
      notification.entries?.some((entry) => !before.entries?.includes(entry)) ??
      false;
    notificationState.items[index] = {
      ...notification,
      dismissed: before.dismissed && !grew
    };
    return;
  }
  notificationState.items = [notification, ...notificationState.items];
}

/** The notifications to show: those the user has not dismissed. */
export function shownNotifications(): AppNotification[] {
  return notificationState.items.filter((item) => !item.dismissed);
}

/**
 * Hide a notification the user is done with. Its source reports it again on
 * every scan or sync while it holds, so it stays in the list, hidden, until
 * the source takes it back or, for a notice with `entries`, reports one it
 * did not before.
 */
export function dismissNotification(id: string): void {
  const item = notificationState.items.find((item) => item.id === id);
  if (item?.onDismiss) void item.onDismiss();
  else if (item) {
    item.dismissed = true;
    if (item.kind === 'update') writeAppStorage(DISMISSED_UPDATE_KEY, id);
  }
}

/** Take back a notification that no longer holds. */
export function removeNotification(id: string): void {
  notificationState.items = notificationState.items.filter(
    (item) => item.id !== id
  );
}

export function clearNotificationsByKind(kind: NotificationKind): void {
  notificationState.items = notificationState.items.filter(
    (item) => item.kind !== kind
  );
}

export async function openNotification(id: string): Promise<void> {
  const notification = notificationState.items.find((item) => item.id === id);
  if (!notification?.onOpen) return;
  await notification.onOpen();
}

export async function scanForUpdateNotifications(force = false): Promise<void> {
  if (!isTauri()) return;
  if (!force && checkedForUpdatesThisSession) return;
  if (getSettingValue('about.scanForUpdates') !== true) return;

  checkedForUpdatesThisSession = true;
  notificationState.updateScanPending = true;
  try {
    const { checkForAvailableUpdate, installAvailableUpdate } =
      await import('$lib/updater');
    const available = await checkForAvailableUpdate();
    if (!available) {
      // A failed check answers null too, so a dismissed offer stays dismissed.
      notificationState.items = notificationState.items.filter(
        (item) => item.kind !== 'update' || item.dismissed
      );
      return;
    }

    const offer = (available: AvailableUpdate) => {
      const id = `update:${available.version}`;
      // An offer the user dismissed stays hidden until a newer one replaces it.
      notificationState.items = notificationState.items.filter(
        (item) => item.kind !== 'update' || item.id === id
      );
      upsertNotification({
        id,
        kind: 'update',
        widgetType: 'update',
        createdAt: Date.now(),
        dismissed: readAppStorage(DISMISSED_UPDATE_KEY) === id,
        data: {
          version: available.version,
          currentVersion: available.currentVersion,
          manual: available.manual !== undefined,
          breaking: available.breaking !== undefined
        },
        onOpen: async () => {
          // The offer can be hours old, and every successful check, this one
          // included, invalidates the id of the coordinated offer before it.
          const latest = await checkForAvailableUpdate({ force: true });
          if (latest) offer(latest);
          await installAvailableUpdate(latest ?? available);
        }
      });
    };
    offer(available);
  } finally {
    notificationState.updateScanPending = false;
  }
}

/** Scan now and every hour, until the returned function is called. */
export function startUpdateScans(): () => void {
  void scanForUpdateNotifications();
  const rescan = setInterval(
    () => void scanForUpdateNotifications(true),
    UPDATE_RESCAN_INTERVAL_MS
  );
  return () => clearInterval(rescan);
}

/** Bumped when the account signs out, so a scan from before drops its
 *  answer. */
let inviteScans = 0;

/** Invitations were for the account that signed out. */
export function dropShareInviteNotifications(): void {
  inviteScans += 1;
  notificationState.items = notificationState.items.filter(
    (item) => item.kind !== 'share-invite'
  );
}

/**
 * Look for invitations to shared folders and show one notification for each.
 * Runs when the app starts, and again whenever the server says an invitation
 * arrived or went away.
 */
export async function scanForShareInviteNotifications(): Promise<void> {
  // A browser lists them from the server that hosts it, see
  // `$lib/browser/sharing`.
  if (!isTauri() && !browserStorageEnabled()) return;
  try {
    const scan = inviteScans;
    const { listIncomingShares } = await import('$lib/api/sharing');
    const shares = await listIncomingShares();
    if (scan !== inviteScans) return;

    // Keep only what still waits, so an invitation that was answered here or
    // on another device, or withdrawn by its sender, disappears.
    const waiting = new Set(
      shares.map((share) => `share-invite:${share.invitation_id}`)
    );
    notificationState.items = notificationState.items.filter(
      (item) => item.kind !== 'share-invite' || waiting.has(item.id)
    );

    for (const share of shares) {
      const id = `share-invite:${share.invitation_id}`;
      // An invitation that was listed before keeps the time it was first
      // seen. Every rescan lists it again for as long as it waits.
      const known = notificationState.items.find((item) => item.id === id);
      upsertNotification({
        id,
        kind: 'share-invite',
        widgetType: 'share-invite',
        createdAt: known?.createdAt ?? Date.now(),
        data: {
          invitationId: share.invitation_id,
          collectionUid: share.collection_uid,
          name: share.name,
          senderUsername: share.sender_username,
          accessLevel: share.access_level,
          senderKey: share.sender_key
        }
      });
    }
  } catch (err) {
    console.debug('[notifications] share invitation scan failed', err);
  }
}
