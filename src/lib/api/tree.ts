/**
 * Tree shape composed from one database snapshot. The renderer
 * doesn't need ordered SQL — it just wants a tree it can map.
 */

import type { Collection } from './collections';
import type { NoteSummary } from './notes';
import { parseCollection } from './collections';
import { parseNoteSummary } from './notes';
import { assertRecord, invokeOrFallback, TauriCommandName } from './core';
import { mockApi } from './mock-store';

export interface FolderNode {
  kind: 'folder';
  id: string;
  name: string;
  position: number;
  parent_collection_id: string | null;
  children: TreeNode[];
}

export interface NoteNode {
  kind: 'note';
  id: string;
  name: string;
  position: number;
  parent_collection_id: string | null;
}

export type TreeNode = FolderNode | NoteNode;

export interface LoadedTree {
  tree: TreeNode[];
  notesById: Record<string, NoteSummary>;
  collectionsById: Record<string, Collection>;
}

export interface LoadedVault extends LoadedTree {
  /** Notes deleted for good that links may still name. */
  deletedNoteIds: string[];
}

/** Load both lists from Rust and weave them into a tree. */
export async function loadTree(): Promise<LoadedVault> {
  const { collections, notes, deletedNoteIds } = await invokeOrFallback(
    TauriCommandName.LoadTree,
    {},
    () => mockApi.loadTree(),
    (value) => {
      const raw = assertRecord(value, 'tree');
      if (!Array.isArray(raw.collections) || !Array.isArray(raw.notes)) {
        throw new Error('tree collections and notes must be arrays');
      }
      const deleted = raw.deleted_notes ?? [];
      if (
        !Array.isArray(deleted) ||
        !deleted.every((id) => typeof id === 'string')
      ) {
        throw new Error('tree deleted_notes must be an array of ids');
      }
      return {
        collections: raw.collections.map(parseCollection),
        notes: raw.notes.map(parseNoteSummary),
        deletedNoteIds: deleted
      };
    }
  );
  return { ...composeTree(collections, notes), deletedNoteIds };
}

export function composeTree(
  collections: Collection[],
  notes: NoteSummary[]
): LoadedTree {
  const folderById = new Map<string, FolderNode>();
  for (const c of collections) {
    folderById.set(c.id, {
      kind: 'folder',
      id: c.id,
      name: c.name,
      position: c.position,
      parent_collection_id: c.parent_collection_id,
      children: []
    });
  }

  const roots: TreeNode[] = [];

  // Plug folders into their parents (or the root array).
  for (const f of folderById.values()) {
    if (f.parent_collection_id) {
      const parent = folderById.get(f.parent_collection_id);
      if (parent) parent.children.push(f);
      else roots.push(f); // dangling parent — surface at root
    } else {
      roots.push(f);
    }
  }

  // Plug notes in.
  for (const n of notes) {
    const node: NoteNode = {
      kind: 'note',
      id: n.id,
      name: n.title,
      position: n.position,
      parent_collection_id: n.parent_collection_id
    };
    if (n.parent_collection_id) {
      const parent = folderById.get(n.parent_collection_id);
      if (parent) parent.children.push(node);
      else roots.push(node);
    } else {
      roots.push(node);
    }
  }

  const notesById: Record<string, NoteSummary> = {};
  for (const n of notes) notesById[n.id] = n;
  const collectionsById: Record<string, Collection> = {};
  for (const c of collections) collectionsById[c.id] = c;

  return { tree: roots, notesById, collectionsById };
}
