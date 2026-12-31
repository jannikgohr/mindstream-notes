import { describe, expect, it } from 'vitest';

import * as Y from 'yjs';

import { drawingSaveInkState } from '$lib/api/drawing';
import { createNote, loadNote, saveNote, trashNote } from '$lib/api/notes';
import { createSaveScheduler } from '$lib/editor/save-scheduler';
import { onAppSuspend } from '$lib/editor/suspend-flush';
import { forgetReplacedNote } from '$lib/notes/replaced-ids';
import { tree } from '$lib/stores/tree.svelte';
import { copyNotice, notesReplaced, onNotesReplaced } from './replaced-notes';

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

  it('sends what was typed until its editor closed into the copy, too', async () => {
    const pulled = await createNote({ title: 'pulled', body: 'theirs' });
    const copy = await createNote({ title: 'copy', body: 'kept' });
    let body = 'kept';
    let made = () => {};
    const firstSave = new Promise<void>((resolve) => (made = resolve));
    const editor = createSaveScheduler({
      noteId: () => pulled.id,
      canSave: () => true,
      capture: () => {
        const typed = body;
        return async () => {
          if (typed === 'one') await firstSave;
          await saveNote({ id: pulled.id, body: typed });
        };
      }
    });
    const stopShell = onNotesReplaced(() => {
      body = 'one';
      editor.schedule();
      void editor.flush();
      body = 'one, two';
      editor.schedule();
      // The shell shows the copy, which closes the editor of the old note.
      void editor.destroy();
      setTimeout(made);
    });
    await notesReplaced([{ old_id: pulled.id, new_id: copy.id }]);
    // The sync that made the copy brought the note itself back.
    forgetReplacedNote(pulled.id);
    await editor.flush();

    expect((await loadNote(copy.id)).body).toBe('one, two');
    expect((await loadNote(pulled.id)).body).toBe('theirs');
    stopShell();
  });
});

it('says that a copy is in the trash before the tree has reloaded', async () => {
  const copy = await createNote({ title: 'copy', body: 'kept' });
  await trashNote(copy.id);
  expect(tree.notesById[copy.id]).toBeUndefined();
  expect(await copyNotice([copy.id])).toBe('note-in-trash');
});
