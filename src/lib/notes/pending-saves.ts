import { currentNoteId } from './replaced-ids';

/**
 * The last save of each note that is on its way to the app. The app makes
 * saves off the main thread and after whatever long change it is making, so
 * a request sent after a save can overtake it.
 */
const pending = new Map<string, Promise<unknown>>();

/** A save asked for under the old id of a note a sync replaced goes to its
 *  copy, so it counts for both. */
function pendingFor(noteId: string): Promise<unknown>[] {
  const id = currentNoteId(noteId);
  return [...pending].flatMap(([saved, save]) =>
    currentNoteId(saved) === id ? [save] : []
  );
}

/** Send a save of the note once the ones before it are made, or have failed.
 *  `send` looks up where the save goes: a sync can replace the note while it
 *  waits. */
export function trackSave<T>(
  noteId: string,
  send: () => Promise<T>
): Promise<T> {
  const earlier = pendingFor(noteId);
  const save = earlier.length ? Promise.allSettled(earlier).then(send) : send();
  pending.set(noteId, save);
  const settled = () => {
    if (pending.get(noteId) === save) pending.delete(noteId);
  };
  save.then(settled, settled);
  return save;
}

/** Resolves once every save asked for so far is made, or has failed. */
export async function savesSettled(): Promise<void> {
  await Promise.allSettled(pending.values());
}

/** Run `read` so that it sees every save of the note asked for before it. */
export async function afterSaves<T>(
  noteId: string,
  read: () => Promise<T>
): Promise<T> {
  for (let saves; (saves = pendingFor(noteId)).length; ) {
    await Promise.allSettled(saves);
    // An editor that closed sends the save it held back right after.
    await new Promise((resolve) => setTimeout(resolve));
  }
  return read();
}
