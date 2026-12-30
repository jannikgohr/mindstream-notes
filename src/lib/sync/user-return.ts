import { syncOnLeave, syncOnReturn } from '$lib/api/sync';
import { flushEditorSavesOnce } from '$lib/editor/suspend-flush';

/** One return raises several events, within a few milliseconds. */
const SAME_RETURN_MS = 50;

/**
 * Have a sync look for news when the user comes back: to the window or tab,
 * or online. Timers stand still while a computer or phone sleeps, and a
 * browser slows them in a hidden tab, so the schedule alone can be late then.
 */
export function watchUserReturn(): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const back = () => {
    clearTimeout(timer);
    timer = setTimeout(() => {
      // Offline, a sync would only report that. `online` follows.
      if (document.hidden || !navigator.onLine) return;
      syncOnReturn().catch((error: unknown) =>
        console.warn('[sync] on return', error)
      );
    }, SAME_RETURN_MS);
  };
  window.addEventListener('focus', back);
  window.addEventListener('online', back);
  document.addEventListener('visibilitychange', back);
  return () => {
    clearTimeout(timer);
    window.removeEventListener('focus', back);
    window.removeEventListener('online', back);
    document.removeEventListener('visibilitychange', back);
  };
}

/**
 * Have what the editors hold saved and sent when the app leaves the screen.
 * A phone stops a hidden app or tab after a few seconds.
 */
export function watchUserLeave(): () => void {
  const gone = async () => {
    if (!document.hidden) return;
    try {
      await flushEditorSavesOnce();
    } catch (error) {
      console.warn('[sync] saving editors on leave failed', error);
    }
    if (!document.hidden) return;
    await syncOnLeave().catch((error: unknown) =>
      console.warn('[sync] on leave', error)
    );
  };
  document.addEventListener('visibilitychange', gone);
  return () => document.removeEventListener('visibilitychange', gone);
}
