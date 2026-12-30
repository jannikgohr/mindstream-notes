import { isMobile } from '$lib/platform';

/**
 * The cursor goes into the text of a new note. The editor opens some time
 * after the user asked for the note, so it takes the cursor once it can take
 * text, unless the user has clicked or focused something since.
 */
let waiting: { noteId?: string } | null = null;

function forget(): void {
  waiting = null;
  document.removeEventListener('focusin', forget, true);
  document.removeEventListener('pointerdown', forget, true);
}

/** Call when the user asks for the note, and the result with its id once it
 *  exists. Not on a phone, where it would bring up the keyboard. */
export function cursorToNewNote(): (noteId: string) => void {
  forget();
  if (isMobile()) return () => {};
  const mine: typeof waiting = (waiting = {});
  document.addEventListener('focusin', forget, true);
  document.addEventListener('pointerdown', forget, true);
  return (noteId) => (mine.noteId = noteId);
}

/** Whether the editor of `noteId` takes the cursor now. True once at most. */
export function takesNewNoteCursor(noteId: string): boolean {
  if (waiting?.noteId !== noteId) return false;
  forget();
  return true;
}
