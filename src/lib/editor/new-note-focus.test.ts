import { expect, it, vi } from 'vitest';
import { cursorToNewNote, takesNewNoteCursor } from './new-note-focus';

it('gives the cursor to the new note once', () => {
  cursorToNewNote()('new');
  expect(takesNewNoteCursor('other')).toBe(false);
  expect(takesNewNoteCursor('new')).toBe(true);
  expect(takesNewNoteCursor('new')).toBe(false);
});

it.each(['focusin', 'pointerdown'])(
  'leaves the cursor to a user who went elsewhere (%s)',
  (event) => {
    const opened = cursorToNewNote();
    opened('new');
    document.body.dispatchEvent(new Event(event, { bubbles: true }));
    expect(takesNewNoteCursor('new')).toBe(false);

    const slow = cursorToNewNote();
    document.body.dispatchEvent(new Event(event, { bubbles: true }));
    slow('new');
    expect(takesNewNoteCursor('new')).toBe(false);
  }
);

it('gives the cursor to the last of two notes', () => {
  const first = cursorToNewNote();
  const second = cursorToNewNote();
  second('second');
  first('first');
  expect(takesNewNoteCursor('first')).toBe(false);
  expect(takesNewNoteCursor('second')).toBe(true);
});

it('leaves the keyboard of a phone down', () => {
  vi.stubGlobal('navigator', { userAgent: 'Mozilla/5.0 (Linux; Android 14)' });
  cursorToNewNote()('new');
  vi.unstubAllGlobals();
  expect(takesNewNoteCursor('new')).toBe(false);
});
