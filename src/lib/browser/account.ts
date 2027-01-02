/**
 * Sign-in and sync for the browser app, against the server that hosts the
 * page. The storage worker does the work with the same Rust code as the app
 * (see `src-tauri/browser-wasm/src/remote.rs`); this module turns its answers
 * into what the API layer returns and the events the app listens for.
 */
import { CommandErrorCode } from '$lib/api/core';
import { isCommandError, toErrorMessage } from '$lib/api/errors';
import { emit, listen, type SyncCompletedPayload } from '$lib/api/events';
import { flushEditorSavesOnce } from '$lib/editor/suspend-flush';
import type { SyncReport } from '$lib/api/sync';
import { hostingServer, pageMayBeHosted } from './server';
import { setSessionHeldByTab } from './tab-session';
import { forgetTrashAgreement } from '$lib/trash/notice.svelte';
import { invokeRemote, onBrowserVaultChange } from './vault';

interface Credentials {
  username: string;
  password: string;
  code?: string;
  remember?: boolean;
}

interface SessionInfo {
  username: string;
  server_url: string;
}

/** A session the worker opened. `remembered`: it was saved for the next
 *  visit, not only held by this tab. */
interface Opened {
  remembered: boolean;
}

type SyncOutcome =
  | { outcome: 'completed'; event: SyncCompletedPayload }
  | { outcome: 'unreachable'; event: { server_url: string; detail: string } }
  | {
      outcome: 'incompatible';
      event: { server_url: string; reason: string };
      message: string;
    }
  | { outcome: 'sessionEnded'; session: SessionInfo; message: string };

/** A sync that stopped, and an event has said why. */
class AnnouncedError extends Error {}

/** The server that hosts the page, or an error saying there is none. */
async function server(): Promise<string> {
  const hosting = await hostingServer();
  if (!hosting)
    throw new Error(
      'Sign-in needs a Mindstream server that hosts this page. This copy of the app has none.'
    );
  return hosting.url;
}

function field(value: string | undefined): string | null {
  const trimmed = value?.trim() ?? '';
  return trimmed.length > 0 ? trimmed : null;
}

export const browserAccount = {
  /** The session the storage worker holds, if any. A saved one comes back
   *  while the server is out of reach too. */
  async session(): Promise<unknown> {
    if (!pageMayBeHosted()) return null;
    const session = await invokeRemote('session');
    if (session === null) setSessionHeldByTab(false);
    return session;
  },

  async login(input: Credentials): Promise<SessionInfo> {
    forgetTrashAgreement();
    const result = (await invokeRemote(
      'login',
      {
        serverUrl: await server(),
        username: input.username,
        password: input.password,
        code: field(input.code)
      },
      { remember: input.remember !== false }
    )) as Opened & { session: SessionInfo };
    setSessionHeldByTab(!result.remembered);
    return result.session;
  },

  /** True when the saved sign-in could not be removed, so the next visit
   *  may sign in again. */
  async logout(): Promise<boolean> {
    if (!pageMayBeHosted()) return false;
    const result = (await invokeRemote('logout')) as {
      savedSessionKept?: boolean;
    } | null;
    setSessionHeldByTab(false);
    return result?.savedSessionKept === true;
  },

  async serverInfo(): Promise<unknown> {
    return invokeRemote('server_info', { serverUrl: await server() });
  },

  async signup(input: {
    username: string;
    email: string;
    password: string;
    signupCode?: string;
    inviteLink?: string;
    remember?: boolean;
  }): Promise<unknown> {
    forgetTrashAgreement();
    const opened = (await invokeRemote(
      'signup',
      {
        serverUrl: await server(),
        username: input.username,
        email: input.email,
        password: input.password,
        signupCode: field(input.signupCode),
        inviteLink: field(input.inviteLink)
      },
      { remember: input.remember !== false }
    )) as Opened;
    setSessionHeldByTab(!opened.remembered);
    return opened;
  },

  async recover(input: {
    username: string;
    recoveryKey: string;
    newPassword: string;
    code?: string;
    remember?: boolean;
  }): Promise<unknown> {
    forgetTrashAgreement();
    const opened = (await invokeRemote(
      'recover',
      {
        serverUrl: await server(),
        username: input.username,
        recoveryKey: input.recoveryKey,
        newPassword: input.newPassword,
        code: field(input.code)
      },
      { remember: input.remember !== false }
    )) as Opened;
    setSessionHeldByTab(!opened.remembered);
    return opened;
  },

  /** One sync, between the two events that say that one runs. */
  async sync(): Promise<SyncReport> {
    running++;
    await emit('sync-running', true);
    try {
      return await browserAccount.syncOnce();
    } finally {
      if (--running === 0) await emit('sync-running', false);
    }
  },

  /**
   * One sync, with the events the app sends for it: `sync-completed` when
   * it went through, and the notice for a server that did not answer, that
   * speaks another protocol, or that ended the session.
   */
  async syncOnce(): Promise<SyncReport> {
    asked = leaving = false;
    const started = Date.now();
    lastTry = started;
    // What is on screen goes up, not what the last save held. The worker
    // takes the saves before the sync, in order. One that failed says so on
    // its note, and may need this sync: it names the copy of a replaced note.
    await flushEditorSavesOnce().catch((err) =>
      console.warn('[sync] saving editors before a sync failed', err)
    );
    unsent = undefined;
    allSent = false;
    plan();
    noteLostFolders ??= listen('tree-pulled', (settled) => {
      if (!settled) void rememberLostFolders();
    });
    const result = (await invokeRemote('sync').finally(
      rememberLostFolders
    )) as SyncOutcome;
    switch (result.outcome) {
      case 'completed':
        lastSync = started;
        allSent = !result.event.limits?.length && !result.event.formats?.length;
        plan();
        await emit('sync-completed', result.event);
        // No change feed reaches a browser, so the invitations are looked at
        // again with every sync.
        await emit('invitations-changed', null);
        return result.event.report;
      case 'unreachable':
        await emit('sync-unreachable', result.event);
        throw new AnnouncedError('sync server unreachable');
      case 'incompatible':
        await emit('sync-incompatible', result.event);
        throw new AnnouncedError(result.message);
      case 'sessionEnded':
        setSessionHeldByTab(false);
        await emit('session-ended', result.session);
        throw new AnnouncedError(result.message);
    }
  }
};

/** Hears of them once they are gone, while what the sync sends can still take
 *  long. */
let noteLostFolders: Promise<unknown> | undefined;

/** The user is told of each until they dismiss it. A sync that failed may have
 *  lost one too. */
async function rememberLostFolders(): Promise<void> {
  try {
    const lost = (await invokeRemote('take_lost_folders')) as object[] | null;
    if (!lost?.length) return;
    const { LOST_FOLDER_SETTING } =
      await import('$lib/notifications/sync-status');
    const { setSettingValue } = await import('$lib/settings/store.svelte');
    for (const folder of lost)
      await setSettingValue(LOST_FOLDER_SETTING + crypto.randomUUID(), {
        ...folder,
        at: Date.now()
      });
  } catch (error) {
    console.warn('[sync] lost folders could not be noted', error);
  }
}

/** With the setting "Live", a change made here goes up once no other has
 *  followed it for this long, */
const SETTLE_MS = 2_000;
/** or once it has waited this long, when they go on. Also how long after one
 *  sync for a change the next one comes at the earliest. As in the app, see
 *  `src-tauri/host/src/sync/scheduler.rs`. */
const CHANGES_GAP_MS = 10_000;

export interface BrowserSyncSchedule {
  enabled: boolean;
  intervalSecs: number;
  live: boolean;
}

/**
 * The browser's sync schedule, in place of the app's Rust scheduler. It
 * runs while the tab is open; a sync the server could not take is tried
 * again on the next tick.
 */
let timer: ReturnType<typeof setTimeout> | undefined;
let schedule: BrowserSyncSchedule = {
  enabled: false,
  intervalSecs: 0,
  live: false
};
/** Bumped on every change, so that a loop from before one stops. */
let generation = 0;
/** Syncs under way. The worker runs one after the other. */
let running = 0;
/** When the next tick is due. `undefined` while a sync of the loop runs. */
let nextTick: number | undefined;
/** The changes made here that no sync has taken along yet. */
let unsent: { first: number; last: number } | undefined;
/** The earliest a sync for a change may start. */
let notBefore = 0;
/** When the last sync started, and the last one that went through. */
let lastTry = 0;
let lastSync = 0;
/** The user came back, and no sync has started since. */
let asked = false;
/** The tab was hidden and may be stopped soon, so the next sync for a change
 *  does not wait. One sync, or a return, ends it. */
let leaving = false;
/** The last sync got everything through. After one that did not, changes wait for the tick: the server may be away or full. */
let allSent = false;

export function setBrowserSyncSchedule(next: BrowserSyncSchedule): void {
  const changed =
    next.enabled !== schedule.enabled ||
    next.intervalSecs !== schedule.intervalSecs ||
    next.live !== schedule.live;
  schedule = next;
  if (!changed) return;
  clearTimeout(timer);
  generation += 1;
  notBefore = 0;
  allSent = false;
  asked = false;
  // The first tick comes at once, as the app's does on start.
  nextTick = schedule.enabled ? Date.now() : undefined;
  plan();
}

onBrowserVaultChange(() => {
  const now = Date.now();
  unsent = { first: unsent?.first ?? now, last: now };
  plan();
});

/**
 * The user came back to the tab, or the network did. No change feed reaches
 * a browser, so a sync looks for news: a third of the interval after the last
 * one that went through, or 10 s after one that failed. Returns before it are
 * answered by it, so they make at most three times as many as the schedule.
 */
export function browserSyncOnReturn(): void {
  leaving = false;
  if (!schedule.enabled) return;
  asked = true;
  plan();
}

/** The tab was hidden, and the editors have saved. */
export function browserSyncOnLeave(): void {
  leaving = true;
  plan();
}

/** Wait for the next tick, or for the changes or a return when they are due sooner. */
function plan() {
  if (nextTick === undefined) return;
  const now = Date.now();
  let tick = nextTick;
  if (asked) {
    // Also over when the clock was moved in between.
    const rest = (gap: number, since: number) => gap - Math.abs(now - since);
    const wait = Math.max(
      0,
      rest(CHANGES_GAP_MS, lastTry),
      rest((schedule.intervalSecs * 1000) / 3, lastSync)
    );
    tick = Math.min(tick, now + wait);
  }
  let at = tick;
  if (schedule.live && allSent && unsent) {
    const settled = Math.min(
      unsent.last + SETTLE_MS,
      unsent.first + CHANGES_GAP_MS
    );
    at = Math.min(at, leaving ? now : Math.max(settled, notBefore));
  }
  clearTimeout(timer);
  timer = setTimeout(run, at - now, at < tick, generation);
}

async function run(forChanges: boolean, loop: number) {
  nextTick = undefined;
  try {
    await browserAccount.sync();
  } catch (error) {
    console.warn('[sync] scheduled sync', error);
    if (!(error instanceof AnnouncedError)) {
      await emit(
        'sync-failed',
        isCommandError(error)
          ? error
          : { code: CommandErrorCode.Unknown, message: toErrorMessage(error) }
      );
    }
  }
  if (loop !== generation) return;
  if (forChanges) notBefore = Date.now() + CHANGES_GAP_MS;
  nextTick = Date.now() + schedule.intervalSecs * 1000;
  plan();
}
