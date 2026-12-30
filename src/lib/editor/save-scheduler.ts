import {
  reportClosedUnsaved,
  reportSaveFailure
} from '$lib/notes/save-failures.svelte';
import { clearSaveFailure } from '$lib/stores/note-status.svelte';
import { noteIsGone } from '$lib/notes/note-is-gone';
import {
  flushIncludes,
  onAppSuspend,
  onHeldEditsWanted
} from './suspend-flush';

export const SAVE_DEBOUNCE_MS = 800;
/** Someone who types without a pause has unsaved edits no longer than this. */
const LONGEST_WAIT_MS = 3000;
/** A save holds up the typing in a long note, so there the longest wait is
 *  this many times what the last save took, up to the limit. */
const WAIT_PER_SAVE_TIME = 10;
const WAIT_LIMIT_MS = 10_000;

/** One pending-save contract for debounce, suspend, and component teardown.
 * Capture runs synchronously; persistence runs in capture order. */
export function createSaveScheduler(options: {
  /** The note these saves are of. A failed one is reported on it. */
  noteId?: () => string;
  /** Whether the editor takes edits. One made before the note went to the
   *  trash is still saved after that. */
  canSave: () => boolean;
  /** Take in the edits the editor holds back, such as for a debounce. */
  beforeFlush?: () => void;
  /** Synchronous browser recovery snapshot before the save debounce starts. */
  checkpoint?: () => void;
  /** Null when the edits can no longer be stored, which drops them. */
  capture: () => (() => Promise<void>) | null;
  delayMs?: () => number;
  onError?: (error: unknown) => void;
}) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  /** Runs from the first edit that no save has taken in. */
  let longestTimer: ReturnType<typeof setTimeout> | undefined;
  /** How long the last save took, from its capture on, without the time it
   *  waited for the one before. */
  let saveTime = 0;
  let pending = false;
  let disposed = false;
  let captureVersion = 0;
  let saveTail: Promise<void> = Promise.resolve();
  let saving = 0;
  let failures = 0;
  function stopTimers() {
    clearTimeout(timer);
    clearTimeout(longestTimer);
    timer = longestTimer = undefined;
  }
  function cancel() {
    stopTimers();
    pending = false;
  }
  function longestWait() {
    const wait = Math.max(LONGEST_WAIT_MS, saveTime * WAIT_PER_SAVE_TIME);
    return Math.min(wait, WAIT_LIMIT_MS);
  }
  const flush = () => save(true);
  /** Save the edits made so far. `flush` also waits for those made meanwhile,
   *  which never ends while a peer keeps drawing. */
  const flushOnce = () => save(false);
  async function save(untilIdle: boolean): Promise<void> {
    options.beforeFlush?.();
    while (true) {
      const noteId = options.noteId?.();
      const shouldSave = pending && !(noteId && noteIsGone(noteId));
      cancel();
      if (shouldSave) {
        const version = ++captureVersion;
        const captureStart = performance.now();
        let persist: (() => Promise<void>) | null;
        try {
          // Capture before the first await so teardown may release the document.
          persist = options.capture();
        } catch (error) {
          if (!disposed && version === captureVersion) pending = true;
          options.onError?.(error);
          if (noteId) reportSaveFailure(noteId, error, saveNow);
          throw error;
        }
        if (persist) {
          const save = persist;
          const captureTime = performance.now() - captureStart;
          let start = 0;
          saving += 1;
          saveTail = saveTail
            .catch(() => {})
            .then(() => {
              start = performance.now();
              return save();
            })
            .then(() => {
              if (noteId) clearSaveFailure(noteId);
            })
            .finally(() => {
              saving -= 1;
              saveTime = captureTime + performance.now() - start;
            })
            .catch((error) => {
              failures += 1;
              if (!disposed && version === captureVersion) pending = true;
              options.onError?.(error);
              if (noteId && !disposed) {
                reportSaveFailure(noteId, error, saveNow);
              } else if (noteId && version === captureVersion) {
                void reportClosedUnsaved(noteId, error, save);
              }
              throw error;
            });
        }
      }
      const waiting = saveTail;
      const failedBefore = failures;
      await waiting;
      // A reload/suspend flush also drains edits captured while it was waiting.
      if (waiting === saveTail && !pending) return;
      // The edits of an earlier save that failed are pending again.
      if (!untilIdle && failures === failedBefore) return;
    }
  }
  function schedule() {
    if (disposed || !options.canSave()) return;
    clearTimeout(timer);
    pending = true;
    try {
      options.checkpoint?.();
    } catch (error) {
      options.onError?.(error);
    }
    const delay = options.delayMs?.() ?? SAVE_DEBOUNCE_MS;
    timer = setTimeout(autosave, delay);
    longestTimer ??= setTimeout(autosave, Math.max(delay, longestWait()));
  }
  /** While a save waits for the vault, the edits after it stay in the editor
   *  and go into one save once it is made. Those made during this save have
   *  timers of their own. */
  function autosave() {
    stopTimers();
    if (!saving) return void flushOnce().catch(() => {});
    void saveTail
      .catch(() => {})
      .then(() => (pending ? flushOnce() : undefined))
      .catch(() => {});
  }
  function saveNow(): Promise<void> {
    if (!disposed && options.canSave()) {
      stopTimers();
      pending = true;
    }
    return flush();
  }
  return {
    schedule,
    flush,
    flushOnce,
    saveNow,
    cancel,
    get pending() {
      return pending;
    },
    subscribeSuspend() {
      const stopSuspend = onAppSuspend(
        () => flush(),
        () => flushOnce()
      );
      const stopHeld =
        options.beforeFlush && onHeldEditsWanted(options.beforeFlush);
      return () => {
        stopSuspend();
        stopHeld?.();
      };
    },
    destroy() {
      // Start the final capture while the component's document still exists.
      const last = flush().catch(() => {});
      disposed = true;
      if (saving) flushIncludes(last);
      return last;
    }
  };
}
