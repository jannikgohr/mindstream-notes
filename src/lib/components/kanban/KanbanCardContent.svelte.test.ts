import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, expect, it, vi } from 'vitest';

const h = vi.hoisted(() => ({ requestOpenNote: vi.fn() }));
vi.mock('$lib/stores/open-note-intent.svelte', () => ({
  requestOpenNote: h.requestOpenNote
}));

import { tree } from '$lib/stores/tree.svelte';
import type { NoteSummary } from '$lib/api';
import KanbanCardContent from './KanbanCardContent.svelte';

// happy-dom's parsed comments fail `instanceof Comment`, so Svelte does not
// skip the anchor that opens a fragment and renders the wrong nodes.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

afterEach(() => {
  cleanup();
  tree.notesById = {};
});

it('leaves the press on the note chip to the board and opens the note on click', async () => {
  tree.notesById = {
    n: { id: 'n', title: 'Plan', note_kind: 'markdown' } as NoteSummary
  };
  const onBoard = vi.fn();
  const { container } = render(KanbanCardContent, {
    card: { id: 1, column: 'todo', label: 'Card', linkedNoteId: 'n' },
    cardShape: {}
  });
  container.addEventListener('pointerdown', () => onBoard('pointerdown'));
  container.addEventListener('click', () => onBoard('click'));
  const chip = screen.getByRole('button', { name: 'Open linked note' });

  await fireEvent.pointerDown(chip);
  expect(onBoard.mock.calls).toEqual([['pointerdown']]);
  expect(h.requestOpenNote).not.toHaveBeenCalled();
  await fireEvent.click(chip);
  expect(h.requestOpenNote.mock.calls).toEqual([['n', { preview: true }]]);
  // The board opens the card's editor on a click.
  expect(onBoard).toHaveBeenCalledOnce();
});
