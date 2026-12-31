import { cleanup, render, waitFor } from '@testing-library/svelte';
import { afterEach, expect, it, vi } from 'vitest';
import * as Y from 'yjs';
import { EditorView } from '@codemirror/view';
import type { Note, NoteKind } from '$lib/api';

const TYPST = 'plugin.com.mindstream.typst.document';
const saved = vi.hoisted(() => vi.fn());
vi.mock('$lib/api', async (original) => ({
  ...(await original<typeof import('$lib/api')>()),
  loadNote: async (id: string) =>
    ({ id, body: `Text of ${id}`, yrs_state: [], note_kind: kind }) as unknown,
  saveNote: async ({ id }: { id: string }) => {
    saved(id);
    return { id };
  }
}));
vi.mock('$lib/stores/tree.svelte', async (original) => ({
  ...(await original<typeof import('$lib/stores/tree.svelte')>()),
  setNoteBody: async (id: string, body: string) => {
    saved(id);
    return { id, body } as Note;
  }
}));

import { serializeYjsSnapshot } from '$lib/history/snapshot';
import {
  registerPlugin,
  resetPluginRegistry
} from '$lib/plugins/registry.svelte';
import { getNoteHistory } from '$lib/stores/note-history-bridge.svelte';
import typstManifest from '../../../plugins/typst/manifest.json';
import NoteKindRenderer from './NoteKindRenderer.svelte';

let kind: NoteKind = 'markdown';
afterEach(() => {
  cleanup();
  resetPluginRegistry();
});

const restore = (body: string) =>
  void getNoteHistory('a')!.restoreSnapshot(body);
/** Puts a last edit into note `a`, as each editor takes one in. */
const edits: [NoteKind, () => void][] = [
  ['markdown', () => restore('typed last')],
  [
    'kanban',
    () => {
      const doc = new Y.Doc();
      doc.getMap('meta').set('typed', 'last');
      restore(serializeYjsSnapshot('kanban', Y.encodeStateAsUpdate(doc)));
    }
  ],
  [
    TYPST,
    () =>
      EditorView.findFromDOM(document.querySelector('.cm-editor')!)!.dispatch({
        changes: { from: 0, insert: 'typed last' },
        userEvent: 'input.type'
      })
  ]
];

it.each(edits)(
  'saves the last edit of a %s note into it when another note opens',
  async (noteKind, edit) => {
    kind = noteKind;
    registerPlugin(typstManifest);
    const { rerender } = render(NoteKindRenderer, { noteId: 'a', noteKind });
    const open = (id: string) =>
      waitFor(() => expect(getNoteHistory(id)).toBeTruthy(), {
        timeout: 10_000
      });
    await open('a');
    await new Promise((resolve) => setTimeout(resolve));
    saved.mockClear();
    edit();
    await rerender({ noteId: 'b', noteKind });
    await open('b');

    expect(saved.mock.calls).toContainEqual(['a']);
    expect(saved.mock.calls).not.toContainEqual(['b']);
  },
  30_000
);
