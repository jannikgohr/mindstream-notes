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
