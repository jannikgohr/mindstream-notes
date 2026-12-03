/**
 * Resolving a wikilink to a note.
 *
 * ID-backed links carry the note id in their href and need no lookup;
 * a typed `[[Title]]` span is matched by title against the loaded tree,
 * which is why both directions live here.
 */

import { ancestorIsTrash } from '$lib/editor/trash';
import { isDeletedNote } from '$lib/stores/deleted-notes.svelte';
import { tree } from '$lib/stores/tree.svelte';

/* --- Note link resolution -------------------------------------------------- */

// The href format itself is shared with the source-mode plugin (and the
// render-time neutralizer), so it lives at the plugins root. Re-exported
// here so wikilink consumers can still reach everything through this module.
export { noteHref, parseNoteHref } from '../../wikilink-href';

/**
 * What a note link's id leads to. `unknown` covers a note in a space this
 * device has no access to and one that is gone without this device ever
 * having had it: the two look the same from here.
 */
export type NoteLinkTarget = 'note' | 'trashed' | 'deleted' | 'unknown';

export function noteLinkTarget(id: string): NoteLinkTarget {
  // Before the tree loads every link would read as unknown.
  if (!tree.ready) return 'note';
  const note = tree.notesById[id];
  if (note) {
    return note.trashed ||
      ancestorIsTrash(note.parent_collection_id, tree.collectionsById)
      ? 'trashed'
      : 'note';
  }
  const deleted = isDeletedNote(id);
  // Until the answer comes, as for a tree not loaded yet.
  if (deleted === null) return 'note';
  return deleted ? 'deleted' : 'unknown';
}

export function resolveNoteTitleById(id: string, fallback: string): string {
  const title = tree.notesById[id]?.title.trim();
  return title || fallback;
}

/**
 * Find a note by exact title (case-insensitive). Excludes trashed notes
 * so a "ghost" title from the trash doesn't take precedence over a
 * real note with the same name.
 *
 * Same-title collisions: returns the most-recently-modified match, so the
 * same link can lead to different notes as titles are edited.
 */
export function resolveNoteIdByTitle(title: string): string | null {
  const wanted = title.trim().toLowerCase();
  if (!wanted) return null;
  let best: { id: string; modified: string } | null = null;
  for (const note of Object.values(tree.notesById)) {
    if (note.trashed) continue;
    if (note.title.trim().toLowerCase() !== wanted) continue;
    if (!best || note.modified > best.modified) {
      best = { id: note.id, modified: note.modified };
    }
  }
  return best?.id ?? null;
}
