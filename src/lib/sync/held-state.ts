/**
 * Whether a note still holds what an editor had of it.
 *
 * A sync adds to a note's Yjs state, or replaces it: a member is changed to
 * Can view, another device converted the note, a conflict went the other way.
 * An undo history kept over a replacement would bring the replaced edits back.
 */

import * as Y from 'yjs';
import { base64ToBytes, bytesToBase64 } from '$lib/editor/base64';

/** Which insertions and deletions a document or an encoded state has. */
export function heldBy(source: Y.Doc | Uint8Array): string {
  let snapshot: Y.Snapshot;
  if (source instanceof Y.Doc) snapshot = Y.snapshot(source);
  else {
    const { structs, ds } = Y.decodeUpdate(source);
    const clocks = new Map<number, number>();
    for (const { id, length } of structs) {
      const end = id.clock + length;
      clocks.set(id.client, Math.max(clocks.get(id.client) ?? 0, end));
    }
    snapshot = Y.createSnapshot(ds, clocks);
  }
  return bytesToBase64(Y.encodeSnapshot(snapshot));
}

/** Whether the state `stored` has all that `heldBy` named, or more. */
export function holds(stored: Uint8Array, held: string): boolean {
  if (stored.length === 0) return false;
  const doc = new Y.Doc();
  try {
    Y.applyUpdate(doc, stored);
    const has = Y.snapshot(doc);
    const had = Y.decodeSnapshot(base64ToBytes(held));
    for (const [client, clock] of had.sv) {
      if ((has.sv.get(client) ?? 0) < clock) return false;
    }
    const deletions = Y.mergeDeleteSets([has.ds, had.ds]);
    return Y.equalDeleteSets(has.ds, deletions);
  } finally {
    doc.destroy();
  }
}
