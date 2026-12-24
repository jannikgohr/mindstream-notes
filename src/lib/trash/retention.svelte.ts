import { authSession } from '$lib/api/auth.svelte';
import { isTauri } from '$lib/api/core';
import {
  chooseTrashRetention,
  setTrashRetention,
  settleTrashRetention,
  sweepTrashRetention
} from '$lib/api/data';
import { listen, TauriEventName } from '$lib/api/events';
import {
  getSettingValue,
  hasSettingValue,
  setSettingValue
} from '$lib/settings/store.svelte';
import {
  agreeToPurge,
  askForAccount,
  closeTrashNotice,
  mayPurgeTrash,
  trashNotice,
  trashPaused
} from './notice.svelte';
import { TRASH_RETENTION } from './setting';

/** The setting in days, zero for forever. */
function settingDays(): number {
  return Number(getSettingValue(TRASH_RETENTION) ?? 30) || 0;
}

/**
 * The setting as this module last saw or wrote it. Signed in, any other value
 * is the user's change. The setting shows the account's value, so it follows
 * what a sync reads.
 */
let seen: number | null = null;
/** The account's value, if the setting could not be saved to show it. */
let unsaved: number | null = null;
/** What the last sweep went by, so that not every sync starts one. */
let swept: number | null = null;
let queue: Promise<void> = Promise.resolve();

async function pass(force: boolean): Promise<void> {
  // A remembered session may open later, and what is deleted here until then
  // would go from the whole account.
  if (!authSession.known) {
    trashPaused.on = authSession.state.status === 'unknown';
    return;
  }
  const signedIn = authSession.current !== null;
  const days = settingDays();
  const shown = seen;
  const changed = shown !== null && shown !== days;
  const state =
    signedIn && changed
      ? await chooseTrashRetention(days, shown)
      : await settleTrashRetention(
          hasSettingValue(TRASH_RETENTION) ? days : null,
          signedIn
        );
  seen = days;
  // Signed in or out or changed the setting meanwhile: that has its own pass.
  if (
    settingDays() !== days ||
    !authSession.known ||
    (authSession.current !== null) !== signedIn
  )
    return;

  trashPaused.on = !signedIn && state.held;
  let keeps: number | null = days;
  if (signedIn) {
    keeps = state.read && state.pick === null ? state.days : null;
    // A setting that cannot be saved runs this again as it goes back, so the
    // next try waits for a sync.
    const waits = force && state.days === unsaved;
    if (
      state.pick === null &&
      state.days !== null &&
      state.days !== days &&
      !waits
    ) {
      seen = state.days;
      try {
        await setSettingValue(
          TRASH_RETENTION,
          state.days === 0 ? 'forever' : String(state.days)
        );
        unsaved = null;
      } catch (err) {
        // The setting is back at what it was, which is no choice.
        seen = days;
        unsaved = state.days;
        throw err;
      }
    }
    if (state.read && state.pick === null && state.days === null)
      await askForAccount(days);
    else closeTrashNotice();
  } else if (state.held) {
    keeps = null;
    closeTrashNotice();
  } else if (isTauri()) closeTrashNotice();
  else if (!(await mayPurgeTrash(days))) keeps = null;

  if (!keeps) swept = null;
  else if (force || swept !== keeps) {
    swept = keeps;
    if ((await sweepTrashRetention(keeps, signedIn)) > 0) {
      const { refreshTree } = await import('$lib/stores/tree-refresh');
      await refreshTree();
    }
  }
}

function enqueue(job: () => Promise<void>): Promise<void> {
  queue = queue
    .then(job)
    .catch((err) => console.warn('[trash-retention] failed', err));
  return queue;
}

const run = (force: boolean) => enqueue(() => pass(force));

/**
 * Keeps the setting and the account's value together, asks where neither was
 * chosen, and sweeps. Call it in an effect: it runs again when the setting or
 * the session changes. The Rust scheduler repeats the sweep in the native app,
 * and a browser tab does it here while it is open.
 */
export function keepTrashRetention(): () => void {
  void authSession.known;
  void authSession.current;
  void setTrashRetention(settingDays()).catch((err) =>
    console.warn('[trash-retention] scheduler not told', err)
  );
  void run(true);
  const unlisten = listen(TauriEventName.SyncCompleted, () => void run(false));
  const timer = isTauri()
    ? undefined
    : setInterval(() => void run(true), 60 * 60_000);
  return () => {
    clearInterval(timer);
    void unlisten.then((off) => off());
  };
}

/** The user accepts what the notice says. */
export async function answerTrashNotice(): Promise<void> {
  const { days, account } = trashNotice;
  if (days === null) return;
  if (!account) return agreeToPurge();
  closeTrashNotice();
  // Asked again after the next sync if this fails.
  await enqueue(async () => {
    if (authSession.current === null) return;
    await chooseTrashRetention(days, null);
    // A pass under way at the click may have asked once more.
    closeTrashNotice();
  });
}
