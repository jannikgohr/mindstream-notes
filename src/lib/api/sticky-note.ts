import { assertVoid, invokeOrFallback, TauriCommandName } from './core';

/** Open an empty sticky note window. Desktop app only. */
export function openStickyNote(): Promise<void> {
  return invokeOrFallback(
    TauriCommandName.OpenStickyNote,
    undefined,
    () => {
      throw new Error('Sticky notes need the desktop app');
    },
    (value) => assertVoid(value, 'open_sticky_note response')
  );
}

/** Tell the app whether this sticky note has text that quitting would lose. */
export function setStickyNoteFilled(filled: boolean): Promise<void> {
  return invokeOrFallback(
    TauriCommandName.SetStickyNoteFilled,
    { filled },
    () => undefined,
    (value) => assertVoid(value, 'set_sticky_note_filled response')
  );
}

/** Save the text as a Markdown note in the vault used last, and open it there. */
export function convertStickyNote(text: string): Promise<void> {
  return invokeOrFallback(
    TauriCommandName.ConvertStickyNote,
    { text },
    () => {
      throw new Error('Sticky notes need the desktop app');
    },
    (value) => assertVoid(value, 'convert_sticky_note response')
  );
}
