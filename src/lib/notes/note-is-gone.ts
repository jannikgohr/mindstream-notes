import { isDeletedNote } from '$lib/stores/deleted-notes.svelte';
import { tree } from '$lib/stores/tree.svelte';
import { pullProgress } from '$lib/sync/pull-progress.svelte';
import { currentNoteId } from './replaced-ids';

/** The tree lacks the note, or the copy a sync replaced it with. */
export function noteIsMissing(id: string): boolean {
  return (
    !tree.notesById[id] &&
    !tree.notesById[currentNoteId(id)] &&
    // A load has worked. `ready` is set after a failed one too.
    tree.snapshotVersion > 0
  );
}

/**
 * Whether nothing can be saved to the note any more: it was deleted for good,
 * or a sync took it away. The tree can lack a note some time before the sync
 * says which copy replaced it, so that alone is not enough.
 */
export function noteIsGone(id: string): boolean {
  return (
    noteIsMissing(id) &&
    (isDeletedNote(currentNoteId(id)) === true || pullProgress.caughtUp)
  );
}
