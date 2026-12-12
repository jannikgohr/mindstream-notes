import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  clearNotificationsByKind,
  dismissNotification,
  notificationState,
  openNotification,
  removeNotification,
  scanForUpdateNotifications,
  shownNotifications,
  upsertNotification
} from './store.svelte';
import type { AppNotification, NotificationKind } from './types';

const notif = (
  id: string,
  kind: NotificationKind = 'generic',
  extra: Partial<AppNotification> = {}
): AppNotification => ({
  id,
  kind,
  // widgetType is decoupled from kind: most kinds render with the generic
  // widget.
  widgetType: kind === 'update' || kind === 'share-invite' ? kind : 'generic',
  createdAt: Date.now(),
  data: {},
  ...extra
});

beforeEach(() => {
  notificationState.items = [];
  notificationState.updateScanPending = false;
});

describe('upsertNotification', () => {
  it('prepends a new notification', () => {
    upsertNotification(notif('a'));
    upsertNotification(notif('b'));
    expect(notificationState.items.map((n) => n.id)).toEqual(['b', 'a']);
  });

  it('replaces an existing notification in place', () => {
    upsertNotification(notif('a', 'generic', { data: { v: 1 } }));
    upsertNotification(notif('a', 'generic', { data: { v: 2 } }));
    expect(notificationState.items).toHaveLength(1);
    expect(notificationState.items[0].data).toEqual({ v: 2 });
  });
});

describe('dismissNotification', () => {
  it('hides the notification while its source reports it again', () => {
    upsertNotification(notif('a', 'sync-limit'));
    upsertNotification(notif('b'));
    dismissNotification('a');
    upsertNotification(notif('a', 'sync-limit'));
    expect(shownNotifications().map((n) => n.id)).toEqual(['b']);
  });

  it('lets the notification come back once its source took it back', () => {
    upsertNotification(notif('a', 'sync-limit'));
    dismissNotification('a');
    clearNotificationsByKind('sync-limit');
    upsertNotification(notif('a', 'sync-limit'));
    expect(shownNotifications().map((n) => n.id)).toEqual(['a']);
  });

  it('brings a notice for a list back when the list gains an entry', () => {
    const quarantine = (entries: string[]) =>
      notif('q', 'sync-quarantine', { entries });
    upsertNotification(quarantine(['x', 'y']));
    dismissNotification('q');
    // Fewer entries, or the same ones again, say nothing new.
    upsertNotification(quarantine(['y']));
    upsertNotification(quarantine(['y']));
    expect(shownNotifications()).toEqual([]);

    // One the user has not seen since dismissing brings it back.
    upsertNotification(quarantine(['y', 'z']));
    expect(shownNotifications().map((n) => n.id)).toEqual(['q']);

    // Dismissed again, it stays hidden until the next new entry.
    dismissNotification('q');
    upsertNotification(quarantine(['y', 'z']));
    expect(shownNotifications()).toEqual([]);
    upsertNotification(quarantine(['x', 'y', 'z']));
    expect(shownNotifications().map((n) => n.id)).toEqual(['q']);
  });
});

describe('removeNotification', () => {
  it('removes the matching notification', () => {
    upsertNotification(notif('a'));
    upsertNotification(notif('b'));
    removeNotification('a');
    expect(notificationState.items.map((n) => n.id)).toEqual(['b']);
  });
});

describe('clearNotificationsByKind', () => {
  it('drops only notifications of the given kind', () => {
    upsertNotification(notif('u1', 'update'));
    upsertNotification(notif('g1', 'generic'));
    upsertNotification(notif('u2', 'update'));
    clearNotificationsByKind('update');
    expect(notificationState.items.map((n) => n.id)).toEqual(['g1']);
  });
});

describe('openNotification', () => {
  it('invokes the onOpen handler when present', async () => {
    const onOpen = vi.fn();
    upsertNotification(notif('a', 'generic', { onOpen }));
    await openNotification('a');
    expect(onOpen).toHaveBeenCalledOnce();
  });

  it('is a no-op for an unknown id or a handler-less notification', async () => {
    upsertNotification(notif('a'));
    await expect(openNotification('missing')).resolves.toBeUndefined();
    await expect(openNotification('a')).resolves.toBeUndefined();
  });
});

describe('scanForUpdateNotifications', () => {
  it('short-circuits outside Tauri without flipping the pending flag', async () => {
    await scanForUpdateNotifications();
    expect(notificationState.updateScanPending).toBe(false);
    expect(notificationState.items).toHaveLength(0);
  });
});
