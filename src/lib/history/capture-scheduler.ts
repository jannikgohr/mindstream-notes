/**
 * The idle "save a version to history" timer every note editor runs.
 *
 * All five editors (markdown, PDF, ink, freeform, kanban) had their own
 * copy of this: the same dirty flag, the same timer, the same
 * capture-and-bump call, differing only in the log label and in one
 * genuine behavioural detail — see {@link HistoryCaptureMode}.
 */

import { getSettingValue } from '$lib/settings/store.svelte';
import {
  captureCurrentNoteVersion,
  captureNoteVersion,
  type VersionAction,
  type VersionOrigin
} from '$lib/api/history';
import type { NoteKind } from '$lib/api';
import { pushToast, withProgressToast } from '$lib/components/toast.svelte';
import { tUi } from '$lib/settings/i18n.svelte';
import { bumpNoteHistory } from '$lib/stores/note-history-bridge.svelte';

/** Idle delay used when the setting is missing or not a positive number. */
export const HISTORY_IDLE_DEFAULT_S = 180;

/**
 * How a fresh edit interacts with an already-armed timer.
 *
 * - `deadline` — leave it running, so the snapshot fires a fixed time
 *   after the *first* edit. Docs that receive updates the user didn't
 *   make (collab peers, a reconnecting provider) can otherwise push a
 *   restarting timer out indefinitely and the snapshot never happens.
 * - `debounce` — restart it, so the snapshot fires once editing has
 *   actually stopped.
 */
export type HistoryCaptureMode = 'deadline' | 'debounce';

export interface HistoryCaptureOptions {
  /**
   * The note whose history is being captured. A function, not a value:
   * the editor's `noteId` prop can change while the component lives, and
   * a capture must land on whichever note is open when it fires.
   */
  noteId(): string;
  /** Prefix for the debug log when a capture fails. */
  label: string;
  /** Trashed notes never capture. */
  isTrashed(): boolean;
  /** False before the doc exists — nothing meaningful to snapshot yet. */
  isReady(): boolean;
  mode: HistoryCaptureMode;
  /**
   * Whether an explicit `snapshotNow()` should no-op when nothing has
   * changed since the last capture.
   */
  snapshotNowRequiresDirty: boolean;
  /** Save the edits made so far. The backend takes a version from what is
   *  saved. */
  save?: () => Promise<void>;
  /**
   * Explicit snapshot source for editors that have no Yjs doc of their own — a
   * body-backed source note (e.g. a Typst document is edited as plain source in
   * `body`). `snapshot()` returns the payload text and `noteKind()` its kind;
   * the version is written with {@link captureNoteVersion} so the timeline holds
   * the raw text, which the editor can restore without decoding a Yjs envelope.
   * Omit both (the default) to let the backend snapshot the note's latest saved
   * state via `captureCurrentNoteVersion`, which is what the markdown / Yjs
   * editors want.
   */
  snapshot?: () => string;
  noteKind?: () => NoteKind;
}

/** What {@link createHistoryCapture}'s `captureThenClear` needs of an editor. */
export interface ClearableNote {
  noteKind: NoteKind;
  /** The note as it is on screen, with what is not saved yet. */
  snapshot(): string;
  /** Save all of that. Rejects when it could not be saved. */
  save(): Promise<void>;
}

/** The configured idle delay in milliseconds. */
export function historyIdleMs(): number {
  const seconds = Number(getSettingValue('data.historyIdleSeconds'));
  return (
    (Number.isFinite(seconds) && seconds > 0
      ? seconds
      : HISTORY_IDLE_DEFAULT_S) * 1000
  );
}

export function createHistoryCapture(options: HistoryCaptureOptions) {
  let timer: ReturnType<typeof setTimeout> | null = null;
  let dirty = false;
  /** An edit made here is among those since the last capture. */
  let localEdit = false;

  function clearTimer() {
    if (timer) {
      clearTimeout(timer);
      timer = null;
    }
  }

  /**
   * Mark the note edited and arm the idle capture. `remote` is a change a
   * peer or a sync brought; the capture counts as this device's when any
   * change since the last one was made here.
   */
  function schedule(origin: VersionOrigin = 'local') {
    if (options.isTrashed()) return;
    dirty = true;
    if (origin === 'local') localEdit = true;
    if (options.mode === 'deadline') {
      if (timer) return;
    } else {
      clearTimer();
    }
    timer = setTimeout(() => {
      timer = null;
      void capture('edited');
    }, historyIdleMs());
  }

  /**
   * Capture a version now. An `edited` capture is skipped when nothing
   * has changed since the last one (unless `force`); explicit actions always
   * capture.
   */
  async function capture(action: VersionAction, force = false) {
    if (!options.isReady()) return;
    if (action === 'edited' && !dirty && !force) return;
    try {
      await store(action);
    } catch (err) {
      console.debug(`[${options.label}] history capture failed`, err);
    }
  }

  /** Whose the changes since the last version are. They count as in one from
   *  here on. */
  function takeOrigin(action: VersionAction): VersionOrigin {
    const remote = action === 'edited' && dirty && !localEdit;
    dirty = false;
    localEdit = false;
    return remote ? 'remote' : 'local';
  }

  /** A version of the note that is open now, for when its save is over. */
  function versionOf(action: VersionAction, origin: VersionOrigin) {
    const noteId = options.noteId();
    // Body-backed editors hand us the snapshot text directly; everyone else
    // lets the backend read the note's latest saved (Yjs) state.
    const text = options.snapshot?.();
    const kind = options.noteKind?.();
    return async () => {
      const created =
        text !== undefined && kind
          ? await captureNoteVersion(noteId, kind, action, text, null, origin)
          : await captureCurrentNoteVersion(noteId, action, null, origin);
      if (created) bumpNoteHistory(noteId);
    };
  }

  /** Store a version. Rejects when that fails. After that, or when the note
   *  could not be saved whole, the changes still count as in no version. */
  async function store(action: VersionAction) {
    const before = { dirty, localEdit };
    // An edit made during the save is for the next version.
    const version = versionOf(action, takeOrigin(action));
    let kept = false;
    try {
      // A drawing is saved even if one of its pictures cannot be.
      const saved = await options.save?.().then(
        () => true,
        () => false
      );
      await version();
      kept = saved !== false;
    } finally {
      if (!kept) {
        dirty ||= before.dirty;
        localEdit ||= before.localEdit;
      }
    }
  }

  /**
   * Keep the note as it is now as a version, then `clear` it. When it cannot
   * be kept, the user is told and nothing is cleared. `clear` returns whether
   * it still could: the note may be closed or read-only by then.
   */
  async function captureThenClear(note: ClearableNote, clear: () => boolean) {
    const noteId = options.noteId();
    const keep = async (snapshot: string) => {
      const created = await captureNoteVersion(
        noteId,
        note.noteKind,
        'edited',
        snapshot
      );
      if (created) bumpNoteHistory(noteId);
    };
    const before = note.snapshot();
    clearTimer();
    try {
      await withProgressToast(tUi('history.clear.running'), async () => {
        await note.save();
        // The saved state, as in every other capture: the same content from
        // the open document can differ in its bytes, and would be a second
        // version. Unless the save took in a later change, such as an undone
        // stroke.
        if (note.snapshot() === before) await store('edited');
        else await keep(before);
      });
    } catch (err) {
      console.error(`[${options.label}] version before clearing failed`, err);
      schedule();
      pushToast(tUi('history.checkpointFailed'), { variant: 'error' });
      return;
    }
    // A stroke, a sync or a peer can add to the note while the version is
    // stored.
    const last = note.snapshot();
    if (options.isTrashed() || !clear() || last === before) return;
    try {
      await keep(last);
    } catch (err) {
      console.error(`[${options.label}] late version failed`, err);
      pushToast(tUi('history.lateCheckpointFailed'), { variant: 'error' });
    }
  }

  /** Manual "refresh history": capture immediately and disarm the timer. */
  async function snapshotNow() {
    clearTimer();
    if (options.snapshotNowRequiresDirty && !dirty) return;
    await capture('edited');
  }

  /**
   * Capture the current state as a starting point even when nothing is dirty —
   * for baseline-on-open, so a note that's never edited still starts its
   * timeline. The backend promotes a note's first version to 'created' and
   * dedups, so reopening unchanged content is a no-op.
   */
  async function baseline() {
    await capture('edited', true);
  }

  /** The editor closes: store what no version has yet, once `saved`, its last
   *  save, is over. The document and the note's id are gone by then. */
  function close(saved: Promise<void>) {
    clearTimer();
    if (!dirty || !options.isReady()) return;
    const version = versionOf('edited', takeOrigin('edited'));
    void saved.then(version).catch((err) => {
      console.debug(`[${options.label}] last history capture failed`, err);
    });
  }

  /** Drop a pending capture without running it (component teardown). */
  function cancel() {
    clearTimer();
  }

  return {
    schedule,
    capture,
    snapshotNow,
    baseline,
    captureThenClear,
    close,
    cancel,
    get dirty() {
      return dirty;
    }
  };
}
