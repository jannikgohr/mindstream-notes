import { describe, expect, it } from 'vitest';
import type { Collection, NoteSummary, TreeItemRef } from '$lib/api';
import cases from '../../../src-tauri/storage-core/src/move_rules/cases.json';
import { moveRefusal } from './move-rules';

const SHARE_META: Record<string, Partial<Collection>> = {
  mine: { shared_by_me: true },
  read_write: { share_id: 'space', shared_role: 'read_write' },
  read_only: { share_id: 'space', shared_role: 'read_only' }
};

const collectionsById = Object.fromEntries(
  cases.folders.map((f) => [
    f.id,
    {
      id: f.id,
      parent_collection_id: f.parent,
      name: f.id,
      position: 0,
      shared_by_me: false,
      ...('share' in f && f.share ? SHARE_META[f.share] : {})
    } as Collection
  ])
);
const notesById = Object.fromEntries(
  cases.notes.map((n) => [
    n.id,
    { id: n.id, parent_collection_id: n.parent, title: n.id } as NoteSummary
  ])
);

describe('moveRefusal', () => {
  it.each(cases.cases)('$name', (c) => {
    const items = c.items.map(([kind, id]) => ({ kind, id }) as TreeItemRef);
    expect(moveRefusal(items, c.target, notesById, collectionsById)).toBe(c.ui);
  });
});
