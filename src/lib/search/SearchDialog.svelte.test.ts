import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor
} from '@testing-library/svelte';
import { tick } from 'svelte';
import {
  afterEach,
  beforeEach,
  describe,
  expect,
  it,
  onTestFinished,
  vi
} from 'vitest';
import type { NoteSummary, SearchHit } from '$lib/api';
import { searchNotes } from '$lib/api';
import { requestOpenNote } from '$lib/stores/open-note-intent.svelte';
import { tree } from '$lib/stores/tree.svelte';
import SearchDialog from './SearchDialog.svelte';
import { closeSearch, openSearch, searchDialog } from './store.svelte';

vi.mock('$lib/api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/api')>()),
  searchNotes: vi.fn()
}));
vi.mock('$lib/stores/open-note-intent.svelte', () => ({
  requestOpenNote: vi.fn()
}));
// See FileExplorer.svelte.test.ts.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

const VIEW = 600;
const ROW = 60;

const hits = (query: string, count: number) =>
  Array.from({ length: count }, (_, i) => ({
    note: {
      id: `${query} ${i}`,
      title: `${query} ${i}`,
      note_kind: 'markdown',
      parent_collection_id: null,
      modified: '2024-10-24T13:05:00Z',
      tags: [] as string[]
    } as NoteSummary,
    snippet: '',
    title_matches: [],
    snippet_matches: []
  })) as SearchHit[];

describe('a long list of search results', () => {
  /** Sends the hits after the first 20, as storage does a moment later. */
  let sendRest = () => {};
  let scrolledTo: (string | undefined)[] = [];
  const input = () => screen.getByRole('textbox', { name: 'Search notes' });
  const drawn = () => [
    ...document.querySelectorAll<HTMLElement>('[data-result-index]')
  ];
  const list = () => drawn()[0].closest<HTMLElement>('.overflow-y-auto')!;
  const selected = () =>
    drawn().filter((row) => row.className.includes('border-accent-brand'));

  async function searchFirst(query: string) {
    await fireEvent.input(input(), { target: { value: query } });
    await waitFor(() => expect(drawn()[0].textContent).toContain(`${query} 0`));
  }
  async function search(query: string) {
    await searchFirst(query);
    sendRest();
    await tick();
  }
  async function scrollTo(top: number) {
    list().scrollTop = top;
    await fireEvent.scroll(list());
  }

  beforeEach(async () => {
    // happy-dom has no layout.
    vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(
      VIEW
    );
    vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockImplementation(
      () => drawn().length * ROW
    );
    vi.mocked(searchNotes).mockImplementation((query, _filters, onBatch) => {
      const all = hits(query, 200);
      onBatch?.(all.slice(0, 20));
      return new Promise((resolve) => {
        sendRest = () => {
          onBatch?.(all.slice(20));
          resolve(all);
        };
      });
    });
    scrolledTo = [];
    vi.spyOn(Element.prototype, 'scrollIntoView').mockImplementation(function (
      this: Element
    ) {
      scrolledTo.push((this as HTMLElement).dataset.resultIndex);
    });
    render(SearchDialog);
    openSearch();
    await screen.findByRole('textbox', { name: 'Search notes' });
    await search('one');
  });
  afterEach(() => {
    closeSearch();
    cleanup();
    vi.restoreAllMocks();
    vi.mocked(requestOpenNote).mockClear();
  });

  it('draws the first rows and says how many there are', () => {
    expect(drawn()).toHaveLength(30);
    const item = drawn()[4].closest('li')!;
    expect(item.getAttribute('aria-posinset')).toBe('5');
    expect(item.getAttribute('aria-setsize')).toBe('200');
  });

  it('draws more near the end of what is drawn, up to all of them', async () => {
    await scrollTo(100);
    expect(drawn()).toHaveLength(30);
    for (let i = 0; i < 10; i++) await scrollTo(drawn().length * ROW - VIEW);
    expect(drawn()).toHaveLength(200);
  });

  it('starts over with the first rows for a new query, unless scrolled down', async () => {
    await scrollTo(30 * ROW - VIEW);
    await search('two');
    expect(drawn()).toHaveLength(60);
    // The arrow keys stop a few pixels below the top.
    await scrollTo(4);
    await search('three');
    expect(drawn()).toHaveLength(30);
  });

  it('keeps the selected row and the drawn rows when the rest arrives', async () => {
    await searchFirst('two');
    expect(drawn()).toHaveLength(20);
    for (let i = 0; i < 3; i++)
      await fireEvent.keyDown(input(), { key: 'ArrowDown' });
    // At the end of the first ones.
    await scrollTo(20 * ROW - VIEW);
    sendRest();
    await tick();
    expect(drawn()).toHaveLength(50);
    expect(selected()).toEqual([drawn()[3]]);
  });

  it('selects and opens rows further down with the keys', async () => {
    for (let i = 0; i < 40; i++)
      await fireEvent.keyDown(input(), { key: 'ArrowDown' });
    expect(selected()).toEqual([drawn()[40]]);
    expect(scrolledTo.at(-1)).toBe('40');
    for (let i = 0; i < 41; i++)
      await fireEvent.keyDown(input(), { key: 'ArrowUp' });
    expect(selected()).toEqual([drawn()[199]]);
    expect(scrolledTo.at(-1)).toBe('199');
    await fireEvent.keyDown(input(), { key: 'Enter' });
    expect(requestOpenNote).toHaveBeenCalledWith('one 199', { preview: true });
  });

  it('has every row for the keys that lead to the last one', async () => {
    await fireEvent.keyDown(input(), { key: 'End' });
    expect(drawn()).toHaveLength(30);
    // The browser scrolls after the key and the dialog moves the focus in its
    // own listener, so the rows have to be there before that one runs.
    let there = 0;
    const count = () => (there = drawn().length);
    screen.getByRole('dialog').addEventListener('keydown', count);
    await fireEvent.keyDown(drawn()[0], { key: 'End' });
    expect(there).toBe(200);
    await search('two');
    expect(drawn()).toHaveLength(30);
    await fireEvent.keyDown(input(), { key: 'Tab', shiftKey: true });
    expect(there).toBe(200);
  });
});

describe('a search that fails', () => {
  afterEach(() => {
    closeSearch();
    cleanup();
    vi.mocked(searchNotes).mockReset();
  });

  it('says so instead of finding nothing, and runs again on request', async () => {
    vi.mocked(searchNotes).mockRejectedValueOnce({
      code: 'database',
      message: 'disk I/O error'
    });
    render(SearchDialog);
    openSearch();
    const input = await screen.findByRole('textbox', { name: 'Search notes' });
    await fireEvent.input(input, { target: { value: 'one' } });

    expect((await screen.findByRole('alert')).textContent).toContain(
      'disk I/O error'
    );
    expect(screen.queryByText(/No notes match/)).toBeNull();

    vi.mocked(searchNotes).mockResolvedValueOnce(hits('one', 1));
    await fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    await waitFor(() =>
      expect(document.querySelector('[data-result-index]')).not.toBeNull()
    );
    expect(screen.queryByRole('alert')).toBeNull();
    expect(document.activeElement).toBe(input);
  });
});

describe('a search that finds nothing', () => {
  const input = () =>
    screen.getByRole('textbox', { name: 'Search notes' }) as HTMLInputElement;

  beforeEach(() => {
    vi.mocked(searchNotes).mockResolvedValue([]);
  });
  afterEach(() => {
    closeSearch();
    cleanup();
  });

  it('names what was searched and clears it, in the field', async () => {
    render(SearchDialog);
    openSearch();
    await screen.findByRole('textbox', { name: 'Search notes' });
    await fireEvent.input(input(), { target: { value: 'zebra' } });
    await screen.findByText(/“zebra”/);

    await fireEvent.click(screen.getByRole('button', { name: 'Clear search' }));
    expect(input().value).toBe('');
    expect(screen.queryByText(/“zebra”/)).toBeNull();
  });

  it('does not blame a filter for notes that were never read', async () => {
    tree.error = 'disk I/O error';
    searchDialog.filtersOpen = true;
    onTestFinished(() => {
      tree.error = null;
      searchDialog.filtersOpen = false;
    });
    render(SearchDialog);
    openSearch();
    await fireEvent.click(
      await screen.findByRole('button', { name: 'Favourites' })
    );
    await screen.findByText(/disk I\/O error/);
    expect(screen.queryByText('No notes match these filters.')).toBeNull();

    await fireEvent.click(
      screen.getAllByRole('button', { name: 'Clear filters' })[0]
    );
    expect(document.activeElement).toBe(input());
  });
});
