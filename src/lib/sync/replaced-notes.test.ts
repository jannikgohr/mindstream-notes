import { describe, expect, it } from 'vitest';

import * as Y from 'yjs';

import { drawingSaveInkState } from '$lib/api/drawing';
import { createNote, loadNote, saveNote } from '$lib/api/notes';
import { onAppSuspend } from '$lib/editor/suspend-flush';
import { notesReplaced, onNotesReplaced } from './replaced-notes';

describe('a note the sync replaced with a copy', () => {
  it('saves what an editor holds into the copy before its tab moves', async () => {
    const copy = await createNote({ title: 'copy', body: 'kept' });
    let typed: string | null = 'kept, and typed since';
    const stopEditor = onAppSuspend(async () => {
      if (typed === null) return;
      const body = typed;
      typed = null;
      await saveNote({ id: 'note_gone', body });
    });
    const seen: string[] = [];
    const stopShell = onNotesReplaced(async (replaced) => {
      seen.push(...replaced.map((r) => r.new_id));
      expect((await loadNote(copy.id)).body).toBe('kept, and typed since');
    });

    await notesReplaced([{ old_id: 'note_gone', new_id: copy.id }]);

    expect(seen).toEqual([copy.id]);
    await saveNote({ id: 'note_gone', body: 'a late save' });
    expect((await loadNote(copy.id)).body).toBe('a late save');

    const ink = new Y.Doc();
    ink.getMap('ink:pages').set('p1', 'stroke');
    await drawingSaveInkState(
      'note_gone',
      Array.from(Y.encodeStateAsUpdate(ink))
    );
    const saved = new Y.Doc();
    Y.applyUpdate(saved, new Uint8Array((await loadNote(copy.id)).yrs_state));
    expect(saved.getMap('ink:pages').get('p1')).toBe('stroke');
    stopShell();
    stopEditor();
  });
});
