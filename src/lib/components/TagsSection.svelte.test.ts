import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { NoteSummary } from '$lib/api';
import { addNoteTag, tree } from '$lib/stores/tree.svelte';
import TagsSection from './TagsSection.svelte';

vi.mock('$lib/stores/tree.svelte', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/stores/tree.svelte')>()),
  addNoteTag: vi.fn()
}));
// See FileExplorer.svelte.test.ts.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

const ROW = 24;
const ROWS_IN_VIEW = 10;
const name = (i: number) => `tag${String(i).padStart(3, '0')}`;

/** A note with one of 301 top-level tags. One of them has 50 tags inside. */
describe('the tag picker with many tags', () => {
  const note = (id: string, tags: string[]) =>
    ({ id, title: id, tags }) as NoteSummary;
  const picker = () => screen.getByRole('dialog', { name: 'Add' });
  const list = () => picker().querySelector<HTMLElement>('.overflow-y-auto')!;
  const input = () => picker().querySelector('input')!;
  const drawn = () =>
    [...picker().querySelectorAll<HTMLElement>('[data-row]')].map(
      (row) => row.dataset.row
    );
  const row = (path: string) =>
    picker().querySelector<HTMLElement>(`[data-row="${path}"]`)!;
  const pick = (path: string) => row(path).querySelectorAll('button')[1];
  const heightDrawn = () =>
    [...list().querySelectorAll<HTMLElement>('[role="presentation"]')].reduce(
      (sum, gap) => sum + parseFloat(gap.style.height),
      drawn().length * ROW
    );
  async function scrollTo(index: number) {
    list().scrollTop = index * ROW;
    await fireEvent.scroll(list());
  }

  beforeEach(async () => {
    // happy-dom has no layout.
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(
      function (this: Element) {
        const isRow = this.matches('[data-row]');
        const top = isRow ? -list().scrollTop : 0;
        return { top, height: isRow ? ROW : ROW * ROWS_IN_VIEW } as DOMRect;
      }
    );
    vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(
      ROW * ROWS_IN_VIEW
    );
    const tags = Array.from({ length: 300 }, (_, i) => name(i));
    const nested = Array.from({ length: 50 }, (_, i) => `nest/${name(i)}`);
    tree.notesById = {
      a: note('a', [name(1)]),
      b: note('b', [...tags, ...nested])
    };
    render(TagsSection, { props: { noteId: 'a' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Add' }));
    await tick();
  });
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.mocked(addNoteTag).mockReset();
    tree.notesById = {};
  });

  it('draws the tags around the view and keeps the scroll height', async () => {
    expect(drawn()).toContain(name(5));
    expect(drawn().length).toBeLessThan(40);
    expect(heightDrawn()).toBe(301 * ROW);
    await scrollTo(150);
    expect(drawn()).toContain(name(149));
    expect(drawn()).toContain(name(158));
    expect(drawn()).not.toContain(name(5));
    expect(heightDrawn()).toBe(301 * ROW);
    await fireEvent.click(pick(name(155)));
    expect(addNoteTag).toHaveBeenCalledWith('a', name(155));
  });

  it('keeps the first and last tag that can take the focus', async () => {
    cleanup();
    tree.notesById.a = note('a', [name(0), name(299)]);
    tree.notesById.b = note(
      'b',
      Array.from({ length: 300 }, (_, i) => name(i))
    );
    render(TagsSection, { props: { noteId: 'a' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Add' }));
    await tick();
    await scrollTo(150);
    expect(pick(name(0)).disabled).toBe(true);
    expect(drawn().slice(0, 2)).toEqual([name(0), name(1)]);
    expect(drawn().slice(-2)).toEqual([name(298), name(299)]);
  });

  it('opens and closes a tag with others inside', async () => {
    const chevron = () => row('nest').querySelector('button')!;
    expect(pick('nest').disabled).toBe(true);
    await fireEvent.click(chevron());
    expect(heightDrawn()).toBe(351 * ROW);
    expect(drawn().slice(0, 3)).toEqual([
      'nest',
      `nest/${name(0)}`,
      `nest/${name(1)}`
    ]);
    await fireEvent.click(chevron());
    expect(heightDrawn()).toBe(301 * ROW);
  });

  it('finds a tag that was not drawn, with the one it is in', async () => {
    await fireEvent.input(input(), { target: { value: 'nest/tag04' } });
    expect(drawn()).toEqual([
      'nest',
      ...Array.from({ length: 10 }, (_, i) => `nest/${name(40 + i)}`)
    ]);
    await fireEvent.input(input(), { target: { value: 'TAG299' } });
    expect(drawn()).toEqual([name(299)]);
    await fireEvent.keyDown(input(), { key: 'Enter' });
    expect(addNoteTag).toHaveBeenCalledWith('a', name(299));
  });

  it('offers to create a tag below the ones that match', async () => {
    await fireEvent.input(input(), { target: { value: 'tag29' } });
    expect(drawn()).toHaveLength(10);
    const create = [...list().querySelectorAll('button')].at(-1)!;
    expect(create.textContent).toContain('tag29');
    await fireEvent.click(create);
    expect(addNoteTag).toHaveBeenCalledWith('a', 'tag29');
  });

  it('starts at the top again when it was closed scrolled down', async () => {
    await scrollTo(200);
    const add = screen.getByRole('button', { name: 'Add' });
    await fireEvent.click(add);
    expect(screen.queryByRole('dialog', { name: 'Add' })).toBeNull();
    await fireEvent.click(add);
    await tick();
    expect(drawn()).toContain(name(5));
  });
});
