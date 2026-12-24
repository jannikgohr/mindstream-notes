import {
  cleanup,
  fireEvent,
  render,
  screen,
  within
} from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { afterEach, expect, it, vi } from 'vitest';

const h = vi.hoisted(() => ({ runPluginScript: vi.fn() }));
vi.mock('./run-script', () => ({ runPluginScript: h.runPluginScript }));
vi.mock('$lib/components/NoteRowActions.svelte', () => ({ default: () => {} }));
vi.mock('./SchemaGraph.svelte', () => ({ default: () => {} }));

import { setActiveNote } from '$lib/state.svelte';
import { tree } from '$lib/stores/tree.svelte';
import type { NoteSummary } from '$lib/api';
import PluginSchemaView from './PluginSchemaView.svelte';
import type { SidebarNoteRows } from './sidebar-views';

// happy-dom's parsed comments fail `instanceof Comment`, so Svelte does not
// skip the anchor that opens a fragment and renders the wrong nodes.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

let source = 0;
const props = () => ({
  ref: {
    pluginId: 'p',
    view: { render: { type: 'schema' as const, render: 'r', onEvent: 'e' } }
  },
  source: `plugin:p:${source++}`
});

afterEach(() => {
  cleanup();
  tree.notesById = {};
  setActiveNote(null);
});

it('says it is loading until the plugin has drawn the view', async () => {
  let draw = (_: unknown) => {};
  h.runPluginScript.mockReturnValueOnce(new Promise((r) => (draw = r)));
  render(PluginSchemaView, props());
  expect(screen.getByLabelText('Loading')).toBeTruthy();
  draw({ view: { type: 'text', text: 'Nothing here' } });
  expect(await screen.findByText('Nothing here')).toBeTruthy();
  expect(screen.queryByLabelText('Loading')).toBeNull();
});

it.each([
  ['broken', 'broken'],
  ['', 'Error']
])(
  'stops loading when the first draw fails with "%s"',
  async (message, shown) => {
    vi.spyOn(console, 'error').mockImplementationOnce(() => {});
    h.runPluginScript.mockRejectedValueOnce(new Error(message));
    render(PluginSchemaView, props());
    expect(await screen.findByText(shown)).toBeTruthy();
    expect(screen.queryByLabelText('Loading')).toBeNull();
  }
);

it('gives a view that follows the open note the last one behind a view tab', async () => {
  h.runPluginScript.mockResolvedValue({
    view: { type: 'text', text: 'Drawn' }
  });
  setActiveNote('a');
  setActiveNote(null, true);
  const activeNoteId = async (view: object) => {
    const base = props();
    h.runPluginScript.mockClear();
    render(PluginSchemaView, {
      ...base,
      ref: { ...base.ref, view: { ...base.ref.view, ...view } }
    });
    await screen.findByText('Drawn');
    cleanup();
    return h.runPluginScript.mock.calls[0][2].activeNoteId;
  };
  expect(await activeNoteId({ followsOpenNote: true })).toBe('a');
  expect(await activeNoteId({})).toBeNull();
});

it('renames a note listed twice in the row it was started from', async () => {
  tree.notesById = {
    a: { id: 'a', title: 'A', note_kind: 'markdown' } as NoteSummary
  };
  const row = { label: 'A', on: { effect: 'openNote', noteId: 'a' } };
  h.runPluginScript.mockResolvedValue({
    view: {
      type: 'stack',
      children: [
        { type: 'list', items: [row] },
        { type: 'list', items: [row] }
      ]
    }
  });
  const notes: SidebarNoteRows = {
    select: () => {},
    selected: () => false,
    // As the file tree's does.
    openMenu: (event) => event.stopPropagation(),
    renaming: null,
    renameInput: createRawSnippet(() => ({
      render: () => '<input aria-label="name" />'
    }))
  };
  const base = props();
  const view = render(PluginSchemaView, { ...base, notes });
  await screen.findAllByText('A');
  const inputs = () =>
    screen
      .getAllByRole('listitem')
      .map((item) => within(item).queryAllByRole('textbox').length);

  await view.rerender({ ...base, notes: { ...notes, renaming: 'a' } });
  expect(inputs()).toEqual([1, 0]);
  await view.rerender({ ...base, notes });
  await fireEvent.contextMenu(screen.getAllByText('A')[1]);
  await view.rerender({ ...base, notes: { ...notes, renaming: 'a' } });
  expect(inputs()).toEqual([0, 1]);
});
