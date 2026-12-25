import { flushSync } from 'svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { AccountRetention } from '$lib/api/data';

const ID = 'data.trashRetentionDays';
const account = vi.hoisted(() => ({
  days: null as number | null,
  pick: null as number | null,
  read: false,
  held: false,
  old: 0
}));
const api = vi.hoisted(() => ({
  settle: vi.fn(),
  choose: vi.fn(),
  sweep: vi.fn(async () => 0)
}));
const native = vi.hoisted(() => ({ on: true }));
const saving = vi.hoisted(() => ({ fails: false, tries: 0 }));
const heard = vi.hoisted(() => ({ sync: () => {} }));

vi.mock('$lib/api/core', async (original) => ({
  ...(await original<typeof import('$lib/api/core')>()),
  isTauri: () => native.on
}));
vi.mock('$lib/browser/commands', () => ({
  browserStorageEnabled: () => !native.on
}));
vi.mock('$lib/api/data', () => ({
  settleTrashRetention: api.settle,
  chooseTrashRetention: api.choose,
  sweepTrashRetention: api.sweep,
  setTrashRetention: async () => {},
  trashCounts: async () => ({ notes: account.old, folders: 0 })
}));
vi.mock('$lib/api/events', () => ({
  TauriEventName: { SyncCompleted: 'sync-completed' },
  listen: async (_: string, handler: () => void) => {
    heard.sync = handler;
    return () => {};
  }
}));
vi.mock('$lib/api/auth.svelte', () => ({
  authSession: {
    get current() {
      return session.current;
    },
    get known() {
      return session.status === 'read';
    },
    get state() {
      return { status: session.status };
    }
  }
}));
vi.mock('$lib/settings/store.svelte', () => ({
  getSettingValue: (id: string) => stored[id] ?? '30',
  hasSettingValue: (id: string) => id in stored,
  setSettingValue: async (id: string, value: string) => {
    const before = stored[id];
    stored[id] = value;
    if (!saving.fails) return;
    saving.tries++;
    await Promise.resolve();
    if (before === undefined) delete stored[id];
    else stored[id] = before;
    throw new Error('disk full');
  }
}));

const session = $state<{
  current: { username: string } | null;
  status: 'loading' | 'unknown' | 'read';
}>({ current: null, status: 'read' });
const stored = $state<Record<string, string>>({});
let stop = () => {};
let notice: typeof import('./notice.svelte');
let retention: typeof import('./retention.svelte');

const state = (): AccountRetention => ({
  days: account.days,
  pick: account.pick,
  read: account.read,
  held: account.held
});
/** A sync reads `days`, or writes what this device picked. */
function sync(days = account.days) {
  account.days = account.pick ?? days;
  account.pick = null;
  account.read = true;
  heard.sync();
}
/** Everything the effect set off has run. */
async function passes() {
  for (let i = 0; i < 5; i++) {
    flushSync();
    await new Promise((done) => setTimeout(done));
  }
}
const settled = () => vi.waitFor(() => expect(api.settle).toHaveBeenCalled());

beforeEach(async () => {
  vi.resetModules();
  notice = await import('./notice.svelte');
  retention = await import('./retention.svelte');
  Object.assign(account, {
    days: null,
    pick: null,
    read: false,
    held: false,
    old: 0
  });
  delete stored[ID];
  native.on = true;
  Object.assign(saving, { fails: false, tries: 0 });
  session.current = { username: 'someone' };
  session.status = 'read';
  api.settle.mockReset().mockImplementation(async () => state());
  api.choose.mockReset().mockImplementation(async (days: number) => {
    account.pick = days;
    return state();
  });
  api.sweep.mockClear();
});
afterEach(() => stop());

function start() {
  stop = $effect.root(() => {
    $effect(() => retention.keepTrashRetention());
  });
  flushSync();
}

it('shows the account’s value and writes only what the user changes', async () => {
  start();
  await settled();
  expect(api.settle).toHaveBeenCalledWith(null, true);
  expect(api.sweep).not.toHaveBeenCalled();

  sync(90);
  await vi.waitFor(() => expect(stored[ID]).toBe('90'));
  await vi.waitFor(() => expect(api.sweep).toHaveBeenCalledWith(90, true));
  flushSync();
  expect(api.choose).not.toHaveBeenCalled();

  stored[ID] = 'forever';
  flushSync();
  await vi.waitFor(() => expect(api.choose).toHaveBeenCalledWith(0, 90));
  api.sweep.mockClear();
  sync();
  // Another device changed it, and the server refused this one's 7.
  stored[ID] = '7';
  flushSync();
  await vi.waitFor(() => expect(api.choose).toHaveBeenCalledWith(7, 0));
  account.pick = null;
  sync(90);
  await vi.waitFor(() => expect(stored[ID]).toBe('90'));
  flushSync();
  expect(api.choose).toHaveBeenCalledTimes(2);
  expect(api.sweep).not.toHaveBeenCalledWith(7, true);
});

it('asks once for an account without a value and saves the answer', async () => {
  account.old = 1;
  start();
  await settled();
  expect(notice.trashNotice.days).toBeNull();
  sync();
  await vi.waitFor(() =>
    expect(notice.trashNotice).toEqual({ days: 30, account: true })
  );
  expect(api.sweep).not.toHaveBeenCalled();

  await retention.answerTrashNotice();
  expect(api.choose).toHaveBeenCalledWith(30, null);
  expect(notice.trashNotice.days).toBeNull();
  sync();
  await vi.waitFor(() => expect(api.sweep).toHaveBeenCalledWith(30, true));
  expect(notice.trashNotice.days).toBeNull();
});

it('takes the question back when another device answered', async () => {
  account.old = 1;
  start();
  sync();
  await vi.waitFor(() => expect(notice.trashNotice.days).toBe(30));
  sync(0);
  await vi.waitFor(() => expect(stored[ID]).toBe('forever'));
  await vi.waitFor(() => expect(notice.trashNotice.days).toBeNull());
  expect(api.sweep).not.toHaveBeenCalled();
});

it('takes a setting that could not follow the account for no choice', async () => {
  saving.fails = true;
  const warned = vi.spyOn(console, 'warn').mockImplementation(() => {});
  start();
  await settled();
  sync(0);
  await vi.waitFor(() => expect(warned).toHaveBeenCalled());
  await passes();
  expect(saving.tries).toBe(1);
  saving.fails = false;
  sync();
  await vi.waitFor(() => expect(stored[ID]).toBe('forever'));
  expect(api.choose).not.toHaveBeenCalled();
});

it('drops the question when the session ends', async () => {
  account.old = 1;
  start();
  sync();
  await vi.waitFor(() => expect(notice.trashNotice.days).toBe(30));
  session.current = null;
  const answered = retention.answerTrashNotice();
  flushSync();
  await answered;
  await vi.waitFor(() => expect(api.sweep).toHaveBeenCalledWith(30, false));
  expect(notice.trashNotice.days).toBeNull();
  expect(api.choose).not.toHaveBeenCalled();
});

it('goes by the setting while signed out', async () => {
  session.current = null;
  stored[ID] = '7';
  account.days = 90;
  start();
  await vi.waitFor(() => expect(api.sweep).toHaveBeenCalledWith(7, false));
  expect(api.settle).toHaveBeenCalledWith(7, false);
  expect(stored[ID]).toBe('7');
});

it('does nothing while a remembered session has not opened', async () => {
  session.current = null;
  session.status = 'loading';
  start();
  await passes();
  expect(api.settle).not.toHaveBeenCalled();
  expect(api.sweep).not.toHaveBeenCalled();
  expect(notice.trashPaused.on).toBe(false);

  session.status = 'unknown';
  await passes();
  expect(notice.trashPaused.on).toBe(true);
  expect(api.settle).not.toHaveBeenCalled();

  session.status = 'read';
  flushSync();
  await vi.waitFor(() => expect(api.sweep).toHaveBeenCalledWith(30, false));
});

it('sweeps nothing in a signed-out vault that holds an account', async () => {
  Object.assign(account, { held: true, old: 1 });
  notice.agreeToPurge();
  for (const tauri of [true, false]) {
    native.on = tauri;
    session.current = null;
    stored[ID] = '7';
    start();
    await vi.waitFor(() => expect(notice.trashPaused.on).toBe(true));
    await passes();
    expect(api.sweep).not.toHaveBeenCalled();
    expect(notice.trashNotice.days).toBeNull();

    session.current = { username: 'someone' };
    flushSync();
    await vi.waitFor(() => expect(notice.trashPaused.on).toBe(false));
    stop();
  }
});
