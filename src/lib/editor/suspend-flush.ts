/**
 * Flush-on-suspend hook for note editors.
 *
 * Editors debounce saves through createSaveScheduler. Controlled desktop closes
 * await onAppClose callbacks before destroying any webview. These suspend hooks
 * also cover Android backgrounding and browser navigation, where component
 * teardown cannot reliably run or await saves.
 *
 * Two events, because no single one covers both platforms:
 *
 *   - `visibilitychange` → hidden fires when Android backgrounds the app,
 *     which is the only warning we get before it may be killed. It also
 *     fires on desktop when the window is minimised or occluded, so the
 *     flush must be cheap and idempotent.
 *   - `pagehide` fires on webview teardown and navigation away, including
 *     the paths where `visibilitychange` doesn't fire first.
 *
 * Both can fire for one suspend, so `flush` is called more than once per
 * cycle by design. Callers gate on their own pending-save flag.
 *
 * This is best-effort, not a guarantee. The flush kicks off an async IPC
 * call and the process may die before it lands. It converts "always lose
 * the debounce window" into "usually keep it", which is the most a
 * webview can do here.
 */
type SuspendFlush = () => void | Promise<void>;
/** Each with the flush that saves only the edits made so far. */
const pendingFlushes = new Map<SuspendFlush, SuspendFlush>();
const closeFlushes = new Set<SuspendFlush>();

const heldEdits = new Set<() => void>();

/** `takeIn` puts what an editor still holds back into its next save. */
export function onHeldEditsWanted(takeIn: () => void): () => void {
  heldEdits.add(takeIn);
  return () => heldEdits.delete(takeIn);
}

/** For the moment before editors can turn read-only. They take in nothing
 *  after that. */
export function takeInHeldEdits(): void {
  for (const takeIn of heldEdits) {
    try {
      takeIn();
    } catch (error) {
      console.error('[editor] taking in held edits failed', error);
    }
  }
}

/** Awaits every participant, even if one save fails, then throws the first.
 *  An edit held back can hold an image. Taken in, it joins as another one. */
async function flushAll(flushes: Iterable<SuspendFlush>): Promise<void> {
  takeInHeldEdits();
  const results = await Promise.allSettled(
    [...flushes].map((flush) => Promise.resolve().then(flush))
  );
  const failed = results.find((result) => result.status === 'rejected');
  if (failed?.status === 'rejected') throw failed.reason;
}

export function flushBeforeAppClose(): Promise<void> {
  return flushAll(closeFlushes);
}

export function onAppClose(flush: SuspendFlush): () => void {
  closeFlushes.add(flush);
  return () => {
    closeFlushes.delete(flush);
  };
}

/**
 * Save all mounted editors before an intentional full-page reload, or before
 * anything else that would replace what they show: a restore or a hand-off to
 * another window.
 */
export function flushPendingEditorSaves(): Promise<void> {
  return flushAll(pendingFlushes.keys());
}

/** The same without the edits that come in meanwhile. A peer that keeps
 *  drawing in one of the notes would hold up the other flush for good. */
export function flushEditorSavesOnce(): Promise<void> {
  return flushAll(pendingFlushes.values());
}

/** Have both kinds of flush wait for the last save of an editor that closed. */
export function flushIncludes(save: Promise<void>): void {
  const waiting = () => save;
  pendingFlushes.set(waiting, waiting);
  const stopClose = onAppClose(waiting);
  const settled = () => {
    pendingFlushes.delete(waiting);
    stopClose();
  };
  void save.then(settled, settled);
}

export function onAppSuspend(
  flush: SuspendFlush,
  flushOnce = flush
): () => void {
  if (typeof document === 'undefined') return () => {};
  pendingFlushes.set(flush, flushOnce);
  const stopClose = onAppClose(flush);
  const run = () => {
    try {
      void Promise.resolve(flush()).catch((error) => {
        console.error('[editor] suspend save failed', error);
      });
    } catch (error) {
      console.error('[editor] suspend save failed', error);
    }
  };

  const onVisibility = () => {
    if (document.visibilityState === 'hidden') run();
  };
  const onPageHide = run;

  document.addEventListener('visibilitychange', onVisibility);
  window.addEventListener('pagehide', onPageHide);

  return () => {
    pendingFlushes.delete(flush);
    stopClose();
    document.removeEventListener('visibilitychange', onVisibility);
    window.removeEventListener('pagehide', onPageHide);
  };
}
