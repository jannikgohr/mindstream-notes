import { flushSync } from 'svelte';
import { toStore } from 'svelte/store';
import { beforeEach, describe, expect, it, vi } from 'vitest';

// The bridge pulls tUi (i18n), syncNow (Tauri invoke), isTauri and the
// event listener. Mock all four so the wiring is exercised in isolation;
// the notification store itself is used for real (it's dependency-light).
const { listen, handlers, syncNow, isTauri, refreshAuthSession } = vi.hoisted(
  () => ({
    refreshAuthSession: vi.fn().mockResolvedValue(undefined),
    handlers: {} as Record<string, (p: unknown) => void>,
    listen: vi.fn(
      (event: string, handler: (p: unknown) => void) =>
        new Promise<() => void>((resolve) => {
          (handlers as Record<string, (p: unknown) => void>)[event] = handler;
          resolve(() => delete handlers[event]);
        })
    ),
    syncNow: vi.fn().mockResolvedValue(undefined),
    // Default false so the settings store's import-time hydration takes the
    // non-Tauri fallback path instead of attempting real invokes. Tests
    // that exercise the bridge flip it true explicitly.
    isTauri: vi.fn(() => false)
  })
);

// Preserve the rest of api/core (invokeOrFallback et al.) — the store's
// import-time settings hydration reaches for it — and only stub isTauri.
vi.mock('$lib/api/core', async (importOriginal) => {
  const actual = await importOriginal<typeof import('$lib/api/core')>();
  return { ...actual, isTauri };
});
vi.mock('$lib/api/events', () => ({
  listen,
  TauriEventName: {
    SessionEnded: 'session-ended',
    SyncCompleted: 'sync-completed',
    SyncFailed: 'sync-failed',
    SyncIncompatible: 'sync-incompatible',
    SyncUnreachable: 'sync-unreachable'
  }
}));
vi.mock('$lib/api/sync', () => ({ syncNow }));
const authSession = vi.hoisted(() => ({
  known: true,
  current: null as object | null
}));
vi.mock('$lib/api/auth.svelte', () => ({ authSession, refreshAuthSession }));
// tUi is left real: it resolves synchronously from the bundled en.json,
// so the offline message keeps its `{server}` placeholder for us to assert
// on — and the real module still provides `setLanguage`, which the
// settings store's import-time hydration reaches for.

import type { SyncFormatHold, SyncLimitReached } from '$lib/api/events';
import {
  getSettingValue,
  setSettingValue,
  settings
} from '$lib/settings/store.svelte';
import { subscribeShowFolder } from '$lib/stores/show-folder-intent';
import {
  accountNeedsAttention,
  accountProblems,
  folderProblems
} from './problems';
import {
  dismissNotification,
  notificationState,
  shownNotifications
} from './store.svelte';
import {
  clearServerUnreachable,
  clearSessionEnded,
  clearSyncLimits,
  followLostFolders,
  followSession,
  LOST_FOLDER_SETTING,
  installSyncStatusBridge,
  reportServerUnreachable,
  reportSessionEnded,
  reportFormatHolds,
  reportSyncLimits
} from './sync-status';

const VAULT_FULL: SyncLimitReached = {
  reason: 'storage_full',
  folder_id: null,
  folder_name: null,
  owner: null
};
const ADAS_FOLDER_FULL: SyncLimitReached = {
  reason: 'storage_full',
  folder_id: 'root_1',
  folder_name: 'Trip plans',
  owner: 'ada'
};

function texts(): { id: string; title: string; message: string }[] {
  return notificationState.items.map((item) => ({
    id: item.id,
    ...(item.data as { title: string; message: string })
  }));
}

beforeEach(() => {
  notificationState.items = [];
  for (const key of Object.keys(handlers)) delete handlers[key];
  listen.mockClear();
  syncNow.mockClear();
  refreshAuthSession.mockClear();
  isTauri.mockReturnValue(false);
});

describe('reportServerUnreachable', () => {
  it('surfaces one sync-offline notification with the server in the message', () => {
    reportServerUnreachable('https://etebase.example.ts.net/', 'timed out');
    expect(notificationState.items).toHaveLength(1);
    const n = notificationState.items[0];
    expect(n.kind).toBe('sync-offline');
    expect(n.widgetType).toBe('generic');
    expect((n.data as { message: string }).message).toContain(
      'https://etebase.example.ts.net/'
    );
  });

  it('refreshes in place instead of stacking on repeated failures', () => {
    reportServerUnreachable('https://a/', 'timed out');
    reportServerUnreachable('https://b/', 'timed out');
    expect(notificationState.items).toHaveLength(1);
    expect(
      (notificationState.items[0].data as { message: string }).message
    ).toContain('https://b/');
  });

  it('retries a manual sync when opened', async () => {
    reportServerUnreachable('https://a/', 'timed out');
    await notificationState.items[0].onOpen?.();
    expect(syncNow).toHaveBeenCalledOnce();
  });

  it('swallows a failed retry so opening never throws', async () => {
    syncNow.mockRejectedValueOnce(new Error('still offline'));
    reportServerUnreachable('https://a/', 'timed out');
    await expect(
      notificationState.items[0].onOpen?.()
    ).resolves.toBeUndefined();
  });
});

describe('clearServerUnreachable', () => {
  it('drops the offline notification but leaves others', () => {
    reportServerUnreachable('https://a/', 'timed out');
    notificationState.items.push({
      id: 'other',
      kind: 'generic',
      widgetType: 'generic',
      createdAt: Date.now(),
      data: {}
    });
    clearServerUnreachable();
    expect(notificationState.items.map((n) => n.id)).toEqual(['other']);
  });
});

describe('reportSessionEnded', () => {
  it('names the server and says the notes are still there', () => {
    reportSessionEnded('https://notes.example.com/');
    expect(notificationState.items).toHaveLength(1);
    const n = notificationState.items[0];
    expect(n.kind).toBe('session-ended');
    expect(n.widgetType).toBe('generic');
    const { title, message } = n.data as { title: string; message: string };
    expect(title).toBe('Signed out on this device');
    expect(message).toContain('https://notes.example.com/');
    expect(message).toContain('Your notes are still here');
  });

  it('is told once however often the server refuses', () => {
    reportSessionEnded('https://a/');
    reportSessionEnded('https://a/');
    expect(notificationState.items).toHaveLength(1);
  });

  it('leaves other notifications alone when cleared', () => {
    reportSessionEnded('https://a/');
    reportServerUnreachable('https://a/', 'timed out');
    clearSessionEnded();
    expect(notificationState.items.map((n) => n.kind)).toEqual([
      'sync-offline'
    ]);
  });
});

describe('reportSyncLimits', () => {
  it('says the own storage is full, without naming anyone', () => {
    reportSyncLimits([VAULT_FULL]);
    expect(notificationState.items).toHaveLength(1);
    expect(notificationState.items[0].kind).toBe('sync-limit');
    expect(notificationState.items[0].widgetType).toBe('generic');
    const [{ title, message }] = texts();
    expect(title).toBe('Your storage is full');
    expect(message).toContain('stay on this device');
  });

  it('says whose storage is full in a folder someone else shared', () => {
    reportSyncLimits([ADAS_FOLDER_FULL]);
    const [{ title, message }] = texts();
    expect(title).toBe("ada's storage is full");
    expect(message).toContain('“Trip plans”');
    expect(message).toContain('once ada has made room');
    expect(message).not.toMatch(/\{\w+\}/);
  });

  it('has a sentence for a lapsed plan and for something too large', () => {
    reportSyncLimits([
      { ...VAULT_FULL, reason: 'plan_lapsed' },
      { ...ADAS_FOLDER_FULL, reason: 'item_too_large' }
    ]);
    const shown = texts();
    expect(shown.map((n) => n.title).sort()).toEqual([
      'Something is too large for “Trip plans”',
      'Your plan has ended'
    ]);
    expect(shown.every((n) => !/\{\w+\}/.test(n.message))).toBe(true);
  });

  it('speaks of the server, not a plan, for a body too large for it', () => {
    reportSyncLimits([
      { ...VAULT_FULL, reason: 'too_large_for_server' },
      { ...ADAS_FOLDER_FULL, reason: 'too_large_for_server' }
    ]);
    const shown = texts();
    expect(shown).toHaveLength(2);
    for (const { title, message } of shown) {
      expect(title).toContain('too large');
      expect(message).not.toMatch(/\bplan\b/);
      expect(message).toMatch(/proxy/);
      expect(message).not.toMatch(/\{\w+\}/);
    }
  });

  it('still says something for a limit it has no sentence for', () => {
    reportSyncLimits([{ ...ADAS_FOLDER_FULL, reason: 'a_new_limit' }]);
    const [{ title, message }] = texts();
    expect(title).toBe('“Trip plans” is not taking new changes');
    expect(message).toContain("ada's plan");
  });

  it('gives a folder without a name one to go by', () => {
    reportSyncLimits([{ ...ADAS_FOLDER_FULL, folder_name: null }]);
    expect(texts()[0].message).toContain('“Shared folder”');
  });

  it('is one notice for the own plan however many spaces ran into it', () => {
    reportSyncLimits([
      VAULT_FULL,
      { ...VAULT_FULL, folder_id: 'mine', folder_name: 'Shared by me' }
    ]);
    expect(notificationState.items).toHaveLength(1);
  });

  it('is one notice for each folder on the plan of someone else', () => {
    reportSyncLimits([
      ADAS_FOLDER_FULL,
      { ...ADAS_FOLDER_FULL, folder_id: 'root_2', folder_name: 'Recipes' }
    ]);
    expect(notificationState.items).toHaveLength(2);
  });

  it('keeps a notice in place while the limit holds', () => {
    reportSyncLimits([VAULT_FULL]);
    const first = notificationState.items[0];
    reportSyncLimits([VAULT_FULL]);
    expect(notificationState.items).toHaveLength(1);
    expect(notificationState.items[0].id).toBe(first.id);
    expect(notificationState.items[0].createdAt).toBe(first.createdAt);
  });

  it('stays dismissed while the limit holds, and comes back when it recurs', () => {
    reportSyncLimits([VAULT_FULL]);
    dismissNotification(notificationState.items[0].id);
    reportSyncLimits([VAULT_FULL]);
    expect(shownNotifications()).toEqual([]);

    reportSyncLimits([]);
    reportSyncLimits([VAULT_FULL]);
    expect(shownNotifications()).toHaveLength(1);
  });

  it('takes back what no longer holds and leaves the rest', () => {
    reportSyncLimits([VAULT_FULL, ADAS_FOLDER_FULL]);
    reportServerUnreachable('https://a/', 'timed out');
    reportSyncLimits([ADAS_FOLDER_FULL]);
    expect(notificationState.items.map((n) => n.kind).sort()).toEqual([
      'sync-limit',
      'sync-offline'
    ]);
    expect(texts().some((n) => n.title === "ada's storage is full")).toBe(true);

    reportSyncLimits([]);
    expect(notificationState.items.map((n) => n.kind)).toEqual([
      'sync-offline'
    ]);
  });

  it('can be cleared without touching other notices', () => {
    reportSyncLimits([VAULT_FULL]);
    reportServerUnreachable('https://a/', 'timed out');
    clearSyncLimits();
    expect(notificationState.items.map((n) => n.kind)).toEqual([
      'sync-offline'
    ]);
  });
});

describe('reportFormatHolds', () => {
  const VAULT_PAUSED: SyncFormatHold = {
    reason: 'app_too_old',
    folder_id: null,
    folder_name: null,
    owner: null
  };
  const ADAS_FOLDER_WAITS: SyncFormatHold = {
    reason: 'waiting_for_owner',
    folder_id: 'root_1',
    folder_name: 'Trip plans',
    owner: 'ada'
  };

  it('tells the user to update, or whose update a folder waits for', () => {
    reportFormatHolds([VAULT_PAUSED, ADAS_FOLDER_WAITS]);
    expect(
      texts()
        .map((n) => n.title)
        .sort()
    ).toEqual([
      'Update the app to keep syncing',
      '“Trip plans” waits for ada to update'
    ]);
    reportFormatHolds([
      { ...VAULT_PAUSED, folder_id: 'root_2', folder_name: 'Recipes' }
    ]);
    expect(texts().map((n) => n.title)).toEqual([
      'Update the app to keep syncing “Recipes”'
    ]);
    reportFormatHolds([]);
    expect(notificationState.items).toHaveLength(0);
  });
});

describe('the marks of a lasting problem', () => {
  const ids = (items: { id: string }[]) => items.map((item) => item.id);

  it('marks the account for its own limit, the folder for its owner’s', () => {
    reportSyncLimits([VAULT_FULL, ADAS_FOLDER_FULL]);
    expect(ids(accountProblems())).toEqual(['sync:limit:own:storage_full']);
    expect(folderProblems().map((held) => held.folder_id)).toEqual(['root_1']);

    // Dismissing the notice settles nothing.
    for (const { id } of notificationState.items) dismissNotification(id);
    expect(accountNeedsAttention()).toBe(true);
    expect(folderProblems()).toHaveLength(1);

    const shown: string[] = [];
    const stop = subscribeShowFolder((id) => shown.push(id));
    void folderProblems()[0].notification.onOpen?.();
    stop();
    expect(shown).toEqual(['root_1']);

    reportSyncLimits([]);
    expect(accountNeedsAttention()).toBe(false);
  });

  it('lists being offline on the account page, without a mark on the way', () => {
    reportServerUnreachable('https://a/', 'timed out');
    expect(accountProblems()).toHaveLength(1);
    expect(accountNeedsAttention()).toBe(false);
  });
});

describe('an ended session', () => {
  it('is told again after a restart, until someone signs in', async () => {
    await setSettingValue('account.serverType', 'self-hosted');
    isTauri.mockReturnValue(true);
    const teardown = installSyncStatusBridge();
    await Promise.resolve();
    isTauri.mockReturnValue(false);
    handlers['session-ended']?.({ username: 'ann', server_url: 'https://a/' });
    await vi.waitFor(() =>
      expect(getSettingValue('account.endedSession')).toBe('https://a/')
    );
    teardown();

    notificationState.items = [];
    followSession();
    expect(accountNeedsAttention()).toBe(true);

    authSession.current = {};
    followSession();
    expect(accountNeedsAttention()).toBe(false);
    authSession.current = null;
    followSession();
    expect(accountNeedsAttention()).toBe(false);
  });

  it('does not keep writing to settings it cannot save', async () => {
    await setSettingValue('account.endedSession', 'https://a/');
    authSession.current = {};
    let runs = 0;
    const stop = toStore(() => {
      runs += 1;
      followSession();
    }).subscribe(() => {});
    flushSync();
    runs = 0;
    // What a failed write leaves behind.
    await setSettingValue('account.endedSession', 'https://a/');
    flushSync();
    expect(runs).toBe(0);
    stop();
    authSession.current = null;
  });

  it('is no problem in a vault that is no longer meant to sync', async () => {
    await setSettingValue('account.endedSession', 'https://a/');
    await setSettingValue('account.serverType', 'local-only');
    followSession();
    expect(accountNeedsAttention()).toBe(false);
  });
});

describe('installSyncStatusBridge', () => {
  it('shows the limits a sync ran into and clears them when it has room', async () => {
    isTauri.mockReturnValue(true);
    const teardown = installSyncStatusBridge();
    await Promise.resolve();

    handlers['sync-completed']?.({ limits: [ADAS_FOLDER_FULL] });
    expect(notificationState.items.map((n) => n.kind)).toEqual(['sync-limit']);

    // The same limit on the next sync changes nothing.
    handlers['sync-completed']?.({ limits: [ADAS_FOLDER_FULL] });
    expect(notificationState.items).toHaveLength(1);

    handlers['sync-completed']?.({ limits: [] });
    expect(notificationState.items).toHaveLength(0);

    teardown();
  });

  it('drops the limits of an account the device was signed out of', async () => {
    isTauri.mockReturnValue(true);
    const teardown = installSyncStatusBridge();
    await Promise.resolve();

    handlers['sync-completed']?.({ limits: [VAULT_FULL] });
    handlers['session-ended']?.({
      username: 'ann',
      server_url: 'https://notes.example.com/'
    });
    expect(notificationState.items.map((n) => n.kind)).toEqual([
      'session-ended'
    ]);

    teardown();
  });

  it('wires unreachable→report and completed→clear, and tears down', async () => {
    isTauri.mockReturnValue(true);
    const teardown = installSyncStatusBridge();
    // Let the listen promises resolve so the handlers register.
    await Promise.resolve();

    handlers['sync-unreachable']?.({ server_url: 'https://a/', detail: 'dns' });
    expect(notificationState.items).toHaveLength(1);
    expect(notificationState.items[0].kind).toBe('sync-offline');

    handlers['sync-completed']?.({});
    expect(notificationState.items).toHaveLength(0);

    teardown();
  });

  it('reports a session the server ended, and has the UI sign out', async () => {
    isTauri.mockReturnValue(true);
    const teardown = installSyncStatusBridge();
    await Promise.resolve();

    handlers['session-ended']?.({
      username: 'ann',
      server_url: 'https://notes.example.com/'
    });
    expect(notificationState.items).toHaveLength(1);
    expect(notificationState.items[0].kind).toBe('session-ended');
    expect(refreshAuthSession).toHaveBeenCalledOnce();

    // Signing in again and syncing is what clears it.
    handlers['sync-completed']?.({});
    expect(notificationState.items).toHaveLength(0);

    teardown();
  });

  it('tells of a failing background sync from the second time in a row on', async () => {
    isTauri.mockReturnValue(true);
    const teardown = installSyncStatusBridge();
    await Promise.resolve();
    const failure = {
      code: 'refused',
      reason: 'server_failed',
      message: 'pull: HTTP error 500'
    };

    handlers['sync-failed']?.(failure);
    handlers['sync-completed']?.({});
    handlers['sync-failed']?.(failure);
    expect(notificationState.items).toEqual([]);

    handlers['sync-failed']?.(failure);
    expect(texts()).toEqual([
      {
        id: 'sync:failed',
        title: "Sync isn't working",
        message:
          'The server ran into a problem. Try again later. Your changes stay on this device until sync works again.'
      }
    ]);

    // Trying again shows the reason of that try, or the notice that took over.
    syncNow.mockRejectedValueOnce({
      code: 'unknown',
      message: 'database error: database or disk is full'
    });
    await notificationState.items[0].onOpen?.();
    expect(texts()[0].message).toContain('Free some space');
    syncNow.mockImplementationOnce(async () => {
      handlers['sync-unreachable']?.({ server_url: 'https://a/', detail: '' });
      throw new Error('sync server unreachable');
    });
    await notificationState.items[0].onOpen?.();
    expect(notificationState.items.map((n) => n.kind)).toEqual([
      'sync-offline'
    ]);

    handlers['sync-failed']?.(failure);
    expect(notificationState.items.map((n) => n.kind)).toEqual(['sync-failed']);
    handlers['sync-completed']?.({});
    expect(notificationState.items).toEqual([]);
    teardown();
  });

  it('says which side needs updating until a sync goes through', async () => {
    isTauri.mockReturnValue(true);
    const teardown = installSyncStatusBridge();
    await Promise.resolve();

    handlers['sync-unreachable']?.({ server_url: 'https://a/', detail: 'dns' });
    handlers['sync-incompatible']?.({
      server_url: 'https://a/',
      reason: 'server_protocol_too_old'
    });
    expect(texts()).toEqual([
      {
        id: 'sync:protocol',
        title: 'Sync is paused until the server is updated',
        message:
          'This server uses an older protocol. Ask the server administrator to update it.'
      }
    ]);

    handlers['sync-incompatible']?.({
      server_url: 'https://a/',
      reason: 'server_protocol_too_new'
    });
    expect(texts().map((n) => n.title)).toEqual([
      'Update the app to keep syncing'
    ]);

    handlers['sync-completed']?.({});
    expect(notificationState.items).toHaveLength(0);

    teardown();
  });

  it('is a no-op outside Tauri', () => {
    isTauri.mockReturnValue(false);
    const teardown = installSyncStatusBridge();
    expect(listen).not.toHaveBeenCalled();
    expect(teardown).toBeTypeOf('function');
  });
});

describe('a shared folder that was lost', () => {
  it('has a notice of its own until it is dismissed', async () => {
    const lose = (key: string, name: string, notes: number) =>
      setSettingValue(LOST_FOLDER_SETTING + key, { name, notes, at: 1 });
    const stop = toStore(() => followLostFolders()).subscribe(() => {});
    await lose('a', 'Team', 2);
    await lose('b', 'Trips', 1);
    flushSync();
    const messages = () =>
      shownNotifications().map(
        (item) => (item.data as { message: string }).message
      );
    expect(messages().sort()).toEqual([
      '1 note from “Trips” had unsynced changes. It is in the trash.',
      '2 notes from “Team” had unsynced changes. They are in the trash.'
    ]);

    dismissNotification(LOST_FOLDER_SETTING + 'a');
    await vi.waitFor(() => {
      flushSync();
      expect(messages()).toHaveLength(1);
    });
    // As after a restart.
    notificationState.items = [];
    followLostFolders();
    expect(messages()).toHaveLength(1);
    expect(Object.keys(settings.values)).not.toContain(
      LOST_FOLDER_SETTING + 'a'
    );
    stop();
  });
});
