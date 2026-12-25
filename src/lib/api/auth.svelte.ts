import { assertRequiredString } from '$lib/validation';
/**
 * Etebase auth bridge. Mirror of src-tauri/src/auth/mod.rs.
 *
 * In a browser the storage worker signs in, to the server that hosts the
 * page (see `$lib/browser/server`). Where no server hosts it, the browser is
 * never signed in.
 */

import { flushPendingEditorSaves } from '$lib/editor/suspend-flush';
import {
  assertBoolean,
  assertNumber,
  assertRecord,
  assertString,
  assertVoid,
  TauriCommandName,
  isTauri,
  invokeTauri
} from './core';

export type ServerType = 'managed' | 'self-hosted';

/** The fixed endpoint "managed" mode talks to. Mirrors MANAGED_SERVER_URL in
 *  src-tauri/src/auth/mod.rs — keep both in sync when changing. */
export const MANAGED_SERVER_URL = 'https://api.mindstream-notes.invalid/';

export interface LoginInput {
  serverType: ServerType;
  serverUrl?: string;
  username: string;
  password: string;
  /** From the authenticator, or a backup code. Sent once the server has
   *  asked for one. */
  code?: string;
  /** Browser only: keep the session past this tab. */
  remember?: boolean;
}

export interface SessionInfo {
  username: string;
  /** Resolved server URL (`MANAGED_SERVER_URL` for managed, otherwise the user's). */
  server_url: string;
}

export interface ServerCheckResult {
  ok: boolean;
  status: number;
  url: string;
}

type AuthSessionState =
  | { status: 'loading' }
  | { status: 'unknown' }
  | { status: 'signedOut' }
  | { status: 'signedIn'; session: SessionInfo };

/**
 * Pub/sub for session refreshes. Long-lived consumers can update after a
 * session file change made by another window. Login and logout reload this
 * window so its document receives a CSP for the new account before code runs.
 *
 * The bus lives at the module level so any caller sees the same target;
 * EventTarget is built-in and pulls in no dependencies.
 */
const sessionEvents = new EventTarget();

/**
 * Subscribe to session-state changes. Returns an unsubscribe function
 * — call it from your component's onDestroy (or Svelte's cleanup
 * return) so the listener doesn't leak across hot reloads.
 */
export function onSessionChange(handler: () => void): () => void {
  const listener = () => handler();
  sessionEvents.addEventListener('change', listener);
  return () => sessionEvents.removeEventListener('change', listener);
}

function emitSessionChange() {
  sessionEvents.dispatchEvent(new Event('change'));
}

/**
 * Reactive session store. Cheap to read from any Svelte component
 * (`authSession.current` in a `$derived`) without each one having to
 * keep its own `etebaseSession()` polling state. Hydrated lazily on first read
 * via `refreshAuthSession()`, so the value stays correct across windows that
 * share the underlying session file.
 *
 * `initialised` is false until the first refresh completes, which lets
 * callers distinguish "we're still loading" from "definitely signed
 * out" — important for the settings UI that gates a radio on session
 * state and doesn't want to flicker.
 */
class AuthSessionStore {
  state = $state<AuthSessionState>({ status: 'loading' });
  initialised = $state(false);

  /** Whether `current` is certain: a session that could not be read shows as
   *  signed out too. */
  get known(): boolean {
    return (
      this.state.status === 'signedIn' || this.state.status === 'signedOut'
    );
  }

  get current(): SessionInfo | null {
    return this.state.status === 'signedIn' ? this.state.session : null;
  }

  set current(session: SessionInfo | null) {
    this.state =
      session === null
        ? { status: 'signedOut' }
        : { status: 'signedIn', session };
  }
}

export const authSession = new AuthSessionStore();

/**
 * Pull the live session from Rust into `authSession.current`. Safe to
 * call repeatedly; the Rust side is just a file read + keyring probe.
 * Errors are swallowed and shown as "not signed in", with
 * `authSession.known` false.
 */
let inFlightRefresh: Promise<void> | null = null;

export function refreshAuthSession(): Promise<void> {
  if (inFlightRefresh) return inFlightRefresh;
  inFlightRefresh = (async () => {
    try {
      authSession.current = await etebaseSession();
      emitSessionChange();
    } catch (err) {
      console.warn('[auth] session refresh failed', err);
      authSession.state = { status: 'unknown' };
    } finally {
      authSession.initialised = true;
      inFlightRefresh = null;
    }
  })();
  return inFlightRefresh;
}

// Kick off an initial hydration once at module load so the first
// component that reads `authSession.current` doesn't have to await.
// Tauri-only — outside Tauri the Rust IPC isn't available and
// `etebaseSession()` resolves to null synchronously anyway.
if (typeof window !== 'undefined') {
  void refreshAuthSession();
}

export async function etebaseLogin(input: LoginInput): Promise<SessionInfo> {
  assertLoginInput(input);
  if (!isTauri()) {
    const { browserAccount } = await import('../browser/account');
    const session = await browserAccount.login(input);
    adoptSession(session);
    return session;
  }
  await flushPendingEditorSaves();
  const session = parseSessionInfo(
    await invokeTauri<unknown>(TauriCommandName.EtebaseLogin, {
      args: {
        server_type: input.serverType,
        server_url: input.serverUrl ?? null,
        username: input.username,
        password: input.password,
        code: input.code?.trim() || null
      }
    })
  );
  adoptSession(session);
  return session;
}

/**
 * Take over a session the Rust side has stored: after a sign-in, and after
 * a signup or a recovery once their recovery key has been acknowledged.
 * Reloads the window, for the reason given above `sessionEvents`.
 */
export function adoptSession(session: SessionInfo): void {
  authSession.current = session;
  authSession.initialised = true;
  // The browser has no per-account CSP to load, and a session kept for this
  // tab only lives in the storage worker, which a reload would end.
  if (isTauri()) window.location.reload();
  else emitSessionChange();
}

/** True when a browser could not remove its saved sign-in, which the next
 *  visit would restore. */
export async function etebaseLogout(): Promise<boolean> {
  if (!isTauri()) {
    const { browserAccount } = await import('../browser/account');
    await flushPendingEditorSaves();
    const savedSessionKept = await browserAccount.logout();
    authSession.current = null;
    authSession.initialised = true;
    emitSessionChange();
    return savedSessionKept;
  }
  await flushPendingEditorSaves();
  assertVoid(
    await invokeTauri<unknown>(TauriCommandName.EtebaseLogout),
    'etebase_logout response'
  );
  authSession.current = null;
  authSession.initialised = true;
  window.location.reload();
  return false;
}

export async function etebaseSession(): Promise<SessionInfo | null> {
  if (!isTauri()) {
    const { browserAccount } = await import('../browser/account');
    return parseNullableSessionInfo(await browserAccount.session());
  }
  return parseNullableSessionInfo(
    await invokeTauri<unknown>(TauriCommandName.EtebaseSession)
  );
}

/**
 * Which server type a live session implies, derived from its resolved
 * server URL. The on-disk Etebase session is the source of truth for
 * "where am I connected"; the vault-scoped `account.serverType` setting
 * can be lost (cleared web storage, a fresh WebView profile) while the
 * session survives, so this lets the account UI recover from the session
 * alone instead of decaying to "local-only" and stranding a signed-in
 * user with the server-type radios locked.
 */
export function serverTypeForSession(session: SessionInfo): ServerType {
  assertRequiredString(session.server_url, 'session.server_url');
  const strip = (url: string) => url.replace(/\/+$/, '');
  return strip(session.server_url) === strip(MANAGED_SERVER_URL)
    ? 'managed'
    : 'self-hosted';
}

export async function checkEtebaseServerUrl(
  serverUrl: string
): Promise<ServerCheckResult> {
  assertRequiredString(serverUrl, 'serverUrl');
  if (!isTauri()) {
    throw new Error('Server checks are only available in the app.');
  }
  return parseServerCheckResult(
    await invokeTauri<unknown>(TauriCommandName.CheckEtebaseServerUrl, {
      serverUrl
    })
  );
}

function assertLoginInput(input: LoginInput): void {
  switch (input.serverType) {
    case 'managed':
      break;
    case 'self-hosted':
      assertRequiredString(input.serverUrl ?? '', 'input.serverUrl');
      break;
    default: {
      const _exhaustive: never = input.serverType;
      throw new Error(`input.serverType is unsupported: ${_exhaustive}`);
    }
  }
  assertRequiredString(input.username, 'input.username');
  assertRequiredString(input.password, 'input.password');
}

function parseSessionInfo(value: unknown): SessionInfo {
  const raw = assertRecord(value, 'session info');
  return {
    username: assertString(raw.username, 'session info.username'),
    server_url: assertString(raw.server_url, 'session info.server_url')
  };
}

function parseNullableSessionInfo(value: unknown): SessionInfo | null {
  if (value === null || value === undefined) return null;
  return parseSessionInfo(value);
}

function parseServerCheckResult(value: unknown): ServerCheckResult {
  const raw = assertRecord(value, 'server check result');
  return {
    ok: assertBoolean(raw.ok, 'server check result.ok'),
    status: assertNumber(raw.status, 'server check result.status'),
    url: assertString(raw.url, 'server check result.url')
  };
}
