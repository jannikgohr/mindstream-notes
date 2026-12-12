/**
 * What the UI knows of the items a sync could not read: the list, the
 * notification that says there are some, and the dialog that shows them.
 * See `src-tauri/src/sync/quarantine.rs`.
 */

import { isTauri } from '$lib/api/core';
import { listen, TauriEventName } from '$lib/api/events';
import { listQuarantined, type QuarantinedItem } from '$lib/api/quarantine';
import {
  clearNotificationsByKind,
  notificationState,
  upsertNotification
} from '$lib/notifications/store.svelte';
import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';

export const quarantine = $state<{ items: QuarantinedItem[] }>({ items: [] });

/** The dialog, and which items it shows: `null` for every one. */
export const quarantineDialog = $state<{
  open: boolean;
  uids: string[] | null;
}>({ open: false, uids: null });

export function openQuarantineDialog(items?: readonly QuarantinedItem[]) {
  quarantineDialog.uids = items ? items.map((item) => item.uid) : null;
  quarantineDialog.open = true;
}

const QUARANTINE_KIND = 'sync-quarantine' as const;
const QUARANTINE_ID = 'sync:quarantine';

/** Every `ui` key the notice can ask for. */
export const QUARANTINE_NOTICE_UI_KEYS: readonly string[] = [
  'notifications.sync.quarantine.title.one',
  'notifications.sync.quarantine.title.other',
  'notifications.sync.quarantine.message'
];

/**
 * One notice while any item is set aside, gone when none is. It is the
 * one place that lists them all: an item of the vault this device has no
 * row for has no mark in the file tree.
 */
export function reportQuarantine(items: readonly QuarantinedItem[]): void {
  quarantine.items = [...items];
  if (items.length === 0) {
    clearNotificationsByKind(QUARANTINE_KIND);
    return;
  }
  const shown = notificationState.items.find(
    (item) => item.id === QUARANTINE_ID
  );
  upsertNotification({
    id: QUARANTINE_ID,
    kind: QUARANTINE_KIND,
    widgetType: 'generic',
    createdAt: shown?.createdAt ?? Date.now(),
    entries: items.map((item) => `${item.space ?? ''}/${item.uid}`),
    data: {
      title:
        items.length === 1
          ? tUi('notifications.sync.quarantine.title.one')
          : tUiFormat('notifications.sync.quarantine.title.other', {
              count: items.length
            }),
      message: tUi('notifications.sync.quarantine.message')
    },
    onOpen: () => openQuarantineDialog()
  });
}

export async function refreshQuarantine(): Promise<void> {
  try {
    reportQuarantine(await listQuarantined());
  } catch (err) {
    console.warn('[quarantine] could not list the items sync set aside', err);
  }
}

/** Keep the list current: at start, and after every sync. */
export function installQuarantineBridge(): () => void {
  if (!isTauri()) return () => {};
  void refreshQuarantine();
  const unlisten = listen(TauriEventName.SyncCompleted, () => {
    void refreshQuarantine();
  });
  const unlistenEnded = listen(TauriEventName.SessionEnded, () => {
    void refreshQuarantine();
  });
  return () => {
    void unlisten.then((off) => off());
    void unlistenEnded.then((off) => off());
  };
}
