import { toastNameFailure } from '$lib/account/refusal';
import { cursorToNewNote } from '$lib/editor/new-note-focus';
import { requestOpenNote } from '$lib/stores/open-note-intent.svelte';
import { createNoteIn } from '$lib/stores/tree.svelte';
import { tUi } from '$lib/settings/i18n.svelte';

type RootNoteKind = 'markdown' | 'freeform' | 'ink' | 'kanban';

function rootNoteTitle(kind: RootNoteKind): string {
  switch (kind) {
    case 'freeform':
      return tUi('fileTree.draft.drawing');
    case 'ink':
      return tUi('fileTree.draft.ink');
    case 'kanban':
      return tUi('fileTree.draft.kanban');
    case 'markdown':
      return tUi('fileTree.fallback.noteTitle');
  }
}

export async function createRootNote(kind: RootNoteKind) {
  const title = rootNoteTitle(kind);
  const cursorTo = cursorToNewNote();
  try {
    const id = await createNoteIn(null, title, kind);
    cursorTo(id);
    requestOpenNote(id);
  } catch (err) {
    console.error('[hotkeys] creating a note failed', kind, err);
    toastNameFailure('fileTree.createFailed', title, err);
  }
}
