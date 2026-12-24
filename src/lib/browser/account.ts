/**
 * Sign-in and sync for the browser app, against the server that hosts the
 * page. The storage worker does the work with the same Rust code as the app
 * (see `src-tauri/browser-wasm/src/remote.rs`); this module turns its answers
 * into what the API layer returns and the events the app listens for.
 */
import { emit, type SyncCompletedPayload } from '$lib/api/events';
import { flushPendingEditorSaves } from '$lib/editor/suspend-flush';
import type { SyncReport } from '$lib/api/sync';
import { hostingServer, pageMayBeHosted } from './server';
import { setSessionHeldByTab } from './tab-session';
import { forgetTrashAgreement } from '$lib/trash/notice.svelte';
import { invokeRemote } from './vault';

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

  /**
   * One sync, with the events the app sends for it: `sync-completed` when
   * it went through, and the notice for a server that did not answer, that
   * speaks another protocol, or that ended the session.
   */
  async sync(): Promise<SyncReport> {
    // What is on screen goes up, not what the last save held. The worker
    // takes the saves before the sync, in order.
    await flushPendingEditorSaves();
    const result = (await invokeRemote('sync')) as SyncOutcome;
    switch (result.outcome) {
      case 'completed':
        await emit('sync-completed', result.event);
        // No change feed reaches a browser, so the invitations are looked at
        // again with every sync.
        await emit('invitations-changed', null);
        return result.event.report;
      case 'unreachable':
        await emit('sync-unreachable', result.event);
        throw new Error('sync server unreachable');
      case 'incompatible':
        await emit('sync-incompatible', result.event);
        throw new Error(result.message);
      case 'sessionEnded':
        setSessionHeldByTab(false);
        await emit('session-ended', result.session);
        throw new Error(result.message);
    }
  }
};

/**
 * The browser's sync schedule, in place of the app's Rust scheduler. It
 * runs while the tab is open; a sync the server could not take is tried
 * again on the next tick.
 */
let timer: ReturnType<typeof setTimeout> | undefined;
let schedule = { enabled: false, intervalSecs: 0 };
/** Bumped on every change, so that a loop from before one stops. */
let generation = 0;

export function setBrowserSyncSchedule(next: {
  enabled: boolean;
  intervalSecs: number;
}): void {
  const changed =
    next.enabled !== schedule.enabled ||
    next.intervalSecs !== schedule.intervalSecs;
  schedule = next;
  if (!changed) return;
  clearTimeout(timer);
  timer = undefined;
  generation += 1;
  // The first tick comes at once, as the app's does on start.
  if (schedule.enabled) tick(0, generation);
}

function tick(delayMs: number, loop: number) {
  timer = setTimeout(() => {
    void browserAccount
      .sync()
      .catch((error: unknown) => console.warn('[sync] scheduled sync', error))
      .then(() => {
        if (loop === generation) tick(schedule.intervalSecs * 1000, loop);
      });
  }, delayMs);
}
