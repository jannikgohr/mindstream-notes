/**
 * A drawing's own record that it was in a shared folder.
 *
 * Whoever could edit a drawing there chose its web embeds, so the rule for
 * shared drawings (./embed-policy) goes on after the drawing leaves. The
 * record sits in the drawing's Y.Doc, which carries it over a restart and to
 * the user's other devices.
 *
 * `mark_drawing_shared` in `src-tauri/storage-core/src/yrs_doc.rs` adds an
 * entry whenever a drawing enters or leaves a shared folder, and says why the
 * record is an array. The editor adds one with an edit made in such a folder:
 * unsent edits can end up in the vault without a move.
 */

import type * as Y from 'yjs';

const SHARED_KEY = 'excalidraw:shared';

export function wasInSharedFolder(yDoc: Y.Doc): boolean {
  return yDoc.getArray(SHARED_KEY).length > 0;
}

export function recordSharedFolder(yDoc: Y.Doc): void {
  if (!wasInSharedFolder(yDoc)) yDoc.getArray(SHARED_KEY).push([true]);
}
