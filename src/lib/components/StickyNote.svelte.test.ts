import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor
} from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

type CloseEvent = { preventDefault: () => void };
let closeRequested: ((event: CloseEvent) => void) | undefined;
const destroy = vi.fn(async () => {});
const setStickyNoteFilled = vi.fn(async (_filled: boolean) => {});
const convertStickyNote = vi.fn(async (_text: string) => {});

vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({
    onCloseRequested: async (handler: typeof closeRequested) => {
      closeRequested = handler;
      return () => {};
    },
    destroy
  })
}));
vi.mock('$lib/api/core', () => ({ isTauri: () => true }));
vi.mock('$lib/api/sticky-note', () => ({
  setStickyNoteFilled: (filled: boolean) => setStickyNoteFilled(filled),
  convertStickyNote: (text: string) => convertStickyNote(text)
}));

import StickyNote from './StickyNote.svelte';

// happy-dom's parsed comments fail `instanceof Comment`, so Svelte does not
// skip the anchor that opens a fragment and renders the wrong nodes.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

async function open() {
  render(StickyNote);
  await waitFor(() => expect(closeRequested).toBeDefined());
  return screen.getByRole('textbox');
}

/** Ask the window to close; true when it was let through. */
function close(): boolean {
  const preventDefault = vi.fn();
  closeRequested!({ preventDefault });
  return preventDefault.mock.calls.length === 0;
}

beforeEach(() => {
  closeRequested = undefined;
  vi.clearAllMocks();
});
afterEach(cleanup);

describe('closing a sticky note', () => {
  it('needs no confirmation without text', async () => {
    const editor = await open();
    expect(close()).toBe(true);
    await fireEvent.input(editor, { target: { value: ' \n' } });
    expect(close()).toBe(true);
  });

  it('asks before it deletes text, and keeps it when told to', async () => {
    const editor = await open();
    await fireEvent.input(editor, { target: { value: 'sk-123' } });
    expect(close()).toBe(false);

    const keep = await screen.findByRole('button', { name: 'Keep open' });
    await waitFor(() => expect(document.activeElement).toBe(keep));
    await fireEvent.click(keep);
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect((editor as HTMLTextAreaElement).value).toBe('sk-123');
    expect(destroy).not.toHaveBeenCalled();

    expect(close()).toBe(false);
    await fireEvent.click(
      await screen.findByRole('button', { name: 'Delete' })
    );
    await waitFor(() => expect(destroy).toHaveBeenCalledOnce());
  });

  it('reports whether there is text, never the text', async () => {
    const editor = await open();
    await fireEvent.input(editor, { target: { value: 'sk-123' } });
    await fireEvent.input(editor, { target: { value: 'sk-1234' } });
    await fireEvent.input(editor, { target: { value: '' } });
    expect(setStickyNoteFilled.mock.calls).toEqual([[false], [true], [false]]);
  });
});

describe('converting a sticky note to a note', () => {
  const convertButton = () =>
    screen.getByRole('button', { name: 'Convert to a note' });

  it('closes the window once the note is saved, without asking', async () => {
    const editor = await open();
    expect((convertButton() as HTMLButtonElement).disabled).toBe(true);
    await fireEvent.input(editor, { target: { value: 'A=1\nB=2' } });
    await fireEvent.click(convertButton());
    await waitFor(() => expect(destroy).toHaveBeenCalledOnce());
    expect(convertStickyNote.mock.calls).toEqual([['A=1\nB=2']]);
    expect(screen.queryByRole('alertdialog')).toBeNull();
  });

  it('keeps the text and says why when saving fails', async () => {
    convertStickyNote.mockRejectedValueOnce(new Error('vault is busy'));
    const editor = (await open()) as HTMLTextAreaElement;
    await fireEvent.input(editor, { target: { value: 'sk-123' } });
    await fireEvent.click(convertButton());
    expect((await screen.findByRole('alertdialog')).textContent).toContain(
      'vault is busy'
    );
    expect(destroy).not.toHaveBeenCalled();
    expect(editor.value).toBe('sk-123');
    expect(editor.readOnly).toBe(false);
  });
});
