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
  let timer: ReturnType<typeof setTimeout> | null = null;
  let pending = false;
  let disposed = false;
  let captureVersion = 0;
  let saveTail: Promise<void> = Promise.resolve();
  let saving = 0;
  let failures = 0;
  function cancel() {
    if (timer !== null) clearTimeout(timer);
    timer = null;
    pending = false;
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
          saving += 1;
          saveTail = saveTail
            .catch(() => {})
            .then(save)
            .then(() => {
              if (noteId) clearSaveFailure(noteId);
            })
            .finally(() => (saving -= 1))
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
    cancel();
    pending = true;
    try {
      options.checkpoint?.();
    } catch (error) {
      options.onError?.(error);
    }
    timer = setTimeout(autosave, options.delayMs?.() ?? SAVE_DEBOUNCE_MS);
  }
  /** While a save waits for the vault, the edits after it stay in the editor
   *  and go into one save once it is made. */
  function autosave() {
    timer = null;
    if (!saving) return void flush().catch(() => {});
    void saveTail
      .catch(() => {})
      .then(() => (pending ? flush() : undefined))
      .catch(() => {});
  }
  function saveNow(): Promise<void> {
    if (!disposed && options.canSave()) {
      if (timer !== null) clearTimeout(timer);
      timer = null;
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
