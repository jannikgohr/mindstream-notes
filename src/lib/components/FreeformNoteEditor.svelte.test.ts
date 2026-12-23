import { cleanup, render } from '@testing-library/svelte';
import { afterEach, expect, it, vi } from 'vitest';
import * as Y from 'yjs';
import type { Collection, Note } from '$lib/api';
import {
  recordSharedFolder,
  wasInSharedFolder
} from '$lib/freeform/shared-record';

const NOTE = {
  id: 'n',
  title: 'Sketch',
  note_kind: 'freeform',
  trashed: false,
  pushed: false,
  revision: 1
};
const stored = { yrs_state: [] as number[] };
/** What the canvas was last drawn with. */
let canvas: {
  yDoc: Y.Doc;
  embedsShared: boolean;
  readOnly: boolean;
} | null = null;

vi.mock('$lib/api', async (original) => ({
  ...(await original<typeof import('$lib/api')>()),
  loadNote: async () => ({ ...NOTE, ...stored }) as unknown as Note,
  saveNote: async (input: object) => ({ ...NOTE, ...stored, ...input })
}));
vi.mock('@excalidraw/excalidraw', () => ({
  CaptureUpdateAction: { NEVER: 'NEVER' }
}));
vi.mock('$lib/freeform/ExcalidrawIsland', () => ({
  default: (props: typeof canvas) => {
    canvas = props;
    return null;
  }
}));

import { tree } from '$lib/stores/tree.svelte';
import FreeformNoteEditor from './FreeformNoteEditor.svelte';

function putIn(folder: 'team' | null, trashed = false) {
  tree.collectionsById = {
    team: { id: 'team', parent_collection_id: null, shared_by_me: true }
  } as unknown as Record<string, Collection>;
  tree.notesById = {
    n: { ...NOTE, parent_collection_id: folder, trashed }
  } as unknown as typeof tree.notesById;
  tree.ready = true;
}

async function open() {
  render(FreeformNoteEditor, { noteId: 'n' });
  await vi.waitFor(() => expect(canvas).not.toBeNull());
  return canvas!;
}

afterEach(() => {
  cleanup();
  canvas = null;
  stored.yrs_state = [];
});

it('limits the embeds of a drawing that was in a shared folder before', async () => {
  putIn(null);
  expect((await open()).embedsShared).toBe(false);
  cleanup();
  canvas = null;

  const doc = new Y.Doc();
  recordSharedFolder(doc);
  stored.yrs_state = [...Y.encodeStateAsUpdate(doc)];
  expect((await open()).embedsShared).toBe(true);
});

it('limits them still when the open drawing leaves the shared folder', async () => {
  putIn('team');
  await open();
  // Trashed as well, so that there is a redraw to wait for either way.
  putIn(null, true);
  await vi.waitFor(() => expect(canvas!.readOnly).toBe(true));
  expect(canvas!.embedsShared).toBe(true);
});

it('records the shared folder with an edit made in it, not with a pulled one', async () => {
  putIn('team');
  const { yDoc } = await open();
  const other = new Y.Doc();
  other.getMap('excalidraw:elements').set('b', {});
  Y.applyUpdate(yDoc, Y.encodeStateAsUpdate(other));
  expect(wasInSharedFolder(yDoc)).toBe(false);
  yDoc.getMap('excalidraw:elements').set('a', {});
  expect(wasInSharedFolder(yDoc)).toBe(true);
});
