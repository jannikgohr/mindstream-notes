import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Collection, NoteSummary } from '$lib/api';
import type { QuarantinedItem } from '$lib/api/quarantine';
import { composeTree } from '$lib/api/tree';
import { tree } from '$lib/stores/tree.svelte';
import { setSortDirection } from '$lib/state.svelte';
import { quarantine } from '$lib/sync/quarantine.svelte';
import { importDroppedPdfs } from '$lib/file-drop-import';
import FileExplorer from './FileExplorer.svelte';
import { rowList } from './row-window.svelte';

vi.mock('$lib/api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/api')>()),
  trashCounts: vi.fn(async () => ({ notes: 0, folders: 0 }))
}));
// See FileExplorer.svelte.test.ts.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

vi.mock('$lib/file-drop-import', () => ({ importDroppedPdfs: vi.fn() }));

const observers = new Set<FakeResizeObserver>();
class FakeResizeObserver {
  constructor(private callback: () => void) {}
  observe() {
    observers.add(this);
  }
  unobserve() {}
  disconnect() {
    observers.delete(this);
  }
}

const ROW = 28;
const ROWS_IN_VIEW = 10;

const folder = (id: string, parent: string | null) =>
  ({
    id,
    parent_collection_id: parent,
    name: id,
    position: 0,
    shared_by_me: false
  }) as Collection;
const note = (id: string, parent: string | null) =>
  ({ id, title: id, parent_collection_id: parent, position: 0 }) as NoteSummary;
const name = (i: number) => `note ${String(i).padStart(3, '0')}`;

function seed(collections: Collection[], notes: NoteSummary[]) {
  tree.collectionsById = Object.fromEntries(collections.map((c) => [c.id, c]));
  tree.notesById = Object.fromEntries(notes.map((n) => [n.id, n]));
  tree.tree = composeTree(collections, notes).tree;
  tree.ready = true;
}

describe('rowList', () => {
  const nodes = composeTree(
    [folder('a', null), folder('b', 'a')],
    [note('a1', 'a'), note('b1', 'b'), note('root', null)]
  ).tree;

  it('lists the rows of open folders and where each folder ends', () => {
    expect(rowList(nodes)).toMatchObject({
      keys: ['f:a', 'n:root'],
      ends: [1, 2]
    });
    expect(rowList(nodes, { a: true, b: true })).toMatchObject({
      keys: ['f:a', 'f:b', 'n:b1', 'n:a1', 'n:root'],
      ends: [4, 3, 3, 4, 5]
    });
    // An open folder inside a closed one shows nothing.
    expect(rowList(nodes, { b: true }).keys).toEqual(['f:a', 'n:root']);
  });
});

/** The file tree with one open folder of 300 notes, 10 rows of 28 px in view. */
describe('a long file tree', () => {
  let list: HTMLElement;
  let hidden = false;

  const many = (count = 300) =>
    Array.from({ length: count }, (_, i) => note(name(i), 'Big'));
  const drawn = () =>
    [...list.querySelectorAll<HTMLElement>('[data-note-id]')].map(
      (row) => row.dataset.noteId
    );
  const row = (i: number) =>
    list.querySelector<HTMLElement>(`[data-note-id="${name(i)}"] > button`)!;
  const bigFolder = () =>
    list.querySelector<HTMLElement>('[data-row="f:Big"]')!;
  const heightDrawn = () =>
    [...list.querySelectorAll<HTMLElement>('[style*="height"]')].reduce(
      (sum, gap) => sum + parseFloat(gap.style.height),
      list.querySelectorAll('[data-row]').length * ROW
    );
  async function scrollTo(index: number) {
    list.scrollTop = index * ROW;
    await fireEvent.scroll(list);
  }

  beforeEach(async () => {
    // happy-dom has no layout.
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(
      function (this: Element) {
        if (hidden) return { top: 0, height: 0, bottom: 0 } as DOMRect;
        const isRow = this.matches('[data-row]');
        const top = isRow
          ? -this.closest('[role="group"][aria-label]')!.scrollTop
          : 0;
        const height = isRow ? ROW : ROW * ROWS_IN_VIEW;
        return { top, height, bottom: top + height } as DOMRect;
      }
    );
    vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockImplementation(
      () => (hidden ? 0 : ROW * ROWS_IN_VIEW)
    );
    vi.stubGlobal('ResizeObserver', FakeResizeObserver);
    seed([folder('Big', null), folder('Other', null)], many());
    render(FileExplorer, { props: { source: 'home', onOpenNote: () => {} } });
    list = screen.getByRole('group', { name: 'File tree' });
    // An element without a box ignores a new scroll position.
    let scrollTop = 0;
    Object.defineProperty(list, 'scrollTop', {
      get: () => scrollTop,
      set: (value: number) => {
        if (!hidden) scrollTop = value;
      }
    });
    // An earlier test may have saved the folder as open.
    await tick();
    if (bigFolder().getAttribute('aria-expanded') !== 'true')
      await fireEvent.click(bigFolder());
  });
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    setSortDirection('asc');
  });

  it('draws the rows around the view and keeps the scroll height', async () => {
    expect(drawn()).toContain(name(12));
    expect(drawn().length).toBeLessThan(40);
    expect(heightDrawn()).toBe(302 * ROW);
    await scrollTo(150);
    expect(drawn()).toContain(name(149));
    expect(drawn()).toContain(name(165));
    expect(drawn()).not.toContain(name(12));
    expect(drawn().length).toBeLessThan(60);
    expect(heightDrawn()).toBe(302 * ROW);
  });

  it('selects a range over rows that are not drawn', async () => {
    await fireEvent.click(row(5), { ctrlKey: true });
    await scrollTo(200);
    await fireEvent.click(row(205), { shiftKey: true });
    const dataTransfer = new DataTransfer();
    await fireEvent.dragStart(row(205).parentElement!, { dataTransfer });
    const items = JSON.parse(dataTransfer.getData('application/x-tree-items'));
    expect(items).toHaveLength(201);
  });

  it('keeps the focused row and the ones next to it', async () => {
    const focused = row(5);
    focused.focus();
    await scrollTo(200);
    expect(document.activeElement).toBe(focused);
    expect(drawn().filter((id) => id! < name(20))).toEqual([
      name(4),
      name(5),
      name(6)
    ]);
  });

  it('keeps the row being renamed and what was typed', async () => {
    await fireEvent.click(row(5), { ctrlKey: true });
    row(5).focus();
    await fireEvent.keyDown(row(5), { key: 'F2' });
    const input = await screen.findByDisplayValue(name(5));
    await fireEvent.input(input, { target: { value: 'half ty' } });
    await scrollTo(200);
    expect(screen.getByDisplayValue('half ty')).toBe(input);
    await fireEvent.keyDown(input, { key: 'Escape' });
  });

  it('keeps the dragged row until the drag ends', async () => {
    const source = row(5).parentElement!;
    const dataTransfer = new DataTransfer();
    await fireEvent.dragStart(source, { dataTransfer });
    await fireEvent.click(row(8), { ctrlKey: true });
    await scrollTo(200);
    expect(source.isConnected).toBe(true);
    await fireEvent.dragEnd(source, { dataTransfer });
    expect(source.isConnected).toBe(false);
  });

  it('keeps a new name typed far below, and the rows Tab leads to', async () => {
    const collections = ['Big', 'Mid', 'Next', 'Other'].map((id) =>
      folder(id, null)
    );
    seed(collections, [
      ...many(),
      note('in mid 1', 'Mid'),
      note('in mid 2', 'Mid')
    ]);
    await scrollTo(300);
    await fireEvent.contextMenu(list.querySelector('[data-row="f:Mid"]')!);
    await fireEvent.click(
      await screen.findByRole('menuitem', { name: 'New note' })
    );
    const input = screen.getByRole('textbox');
    await scrollTo(0);
    expect(input.isConnected).toBe(true);
    expect(drawn()).toContain('in mid 2');
    expect(list.querySelector('[data-row="f:Next"]')).toBeTruthy();
  });

  it('marks an unreadable note on its row, and on its folder once closed', async () => {
    quarantine.items = [
      { note_id: name(200), folder_id: 'Big', space_top: null, space: null }
    ] as QuarantinedItem[];
    await tick();
    const marked = () =>
      list
        .querySelector('[data-quarantine-marker]')
        ?.getAttribute('data-quarantine-marker');
    expect(marked()).toBeUndefined();
    await scrollTo(195);
    expect(marked()).toBe(`note:${name(200)}`);
    await fireEvent.click(bigFolder());
    expect(marked()).toBe('folder:Big');
    quarantine.items = [];
  });

  it('stays at the same rows when a sync adds some above', async () => {
    await scrollTo(150);
    const top = list.scrollTop;
    const added = Array.from({ length: 40 }, (_, i) => note(`a ${i}`, 'Big'));
    seed([folder('Big', null), folder('Other', null)], [...added, ...many()]);
    await tick();
    expect(list.scrollTop).toBe(top + 40 * ROW);
    expect(drawn()).toContain(name(149));
    expect(drawn()).toContain(name(158));
  });

  it('makes up for what a sync added while the list was hidden', async () => {
    await scrollTo(150);
    hidden = true;
    const added = Array.from({ length: 40 }, (_, i) => note(`a ${i}`, 'Big'));
    seed([folder('Big', null), folder('Other', null)], [...added, ...many()]);
    await tick();
    hidden = false;
    for (const observer of observers) observer['callback']();
    await tick();
    expect(list.scrollTop).toBe(190 * ROW);
    expect(drawn()).toContain(name(149));
  });

  it('takes no drop on the box in place of rows', async () => {
    const box = list.querySelector('[role="presentation"]')!;
    const dataTransfer = new DataTransfer();
    dataTransfer.items.add(
      new File([''], 'a.pdf', { type: 'application/pdf' })
    );
    await fireEvent.dragOver(box, { dataTransfer });
    expect(list.classList.contains('ring-1')).toBe(false);
    await fireEvent.drop(box, { dataTransfer });
    expect(importDroppedPdfs).not.toHaveBeenCalled();
  });

  it('stays at the same place when the order changes', async () => {
    await scrollTo(20);
    setSortDirection('desc');
    await tick();
    expect(list.scrollTop).toBe(20 * ROW);
    expect(drawn()).toContain(name(275));
  });

  it('shows the end of a list that got shorter than the scroll position', async () => {
    await scrollTo(250);
    seed([folder('Big', null), folder('Other', null)], many(100));
    await tick();
    expect(drawn()).toContain(name(99));
    expect(drawn()).toContain(name(90));
  });
});
