import { afterEach, describe, expect, it, vi } from 'vitest';
const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke }));
import { loadTree } from './tree';

afterEach(() => {
  vi.unstubAllGlobals();
  invoke.mockReset();
});
describe('tree snapshot IPC', () => {
  it('loads folder and note summaries with one command', async () => {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {},
      configurable: true
    });
    const stamp = '2024-01-01T00:00:00Z';
    invoke.mockResolvedValue({
      collections: [
        {
          id: 'f',
          parent_collection_id: null,
          name: 'F',
          position: 0,
          created: stamp,
          modified: stamp,
          shared_by_me: false,
          trashed: false,
          space_id: 'vault'
        }
      ],
      notes: [
        {
          id: 'n',
          parent_collection_id: 'f',
          title: 'N',
          position: 0,
          created: stamp,
          modified: stamp,
          tags: [],
          trashed: true,
          space_id: 'shared',
          favourite: false,
          pushed: false,
          note_kind: 'markdown'
        }
      ]
    });
    try {
      const result = await loadTree();
      expect(invoke).toHaveBeenCalledOnce();
      expect(invoke).toHaveBeenCalledWith('load_tree', {});
      expect(result.tree.map((node) => node.id)).toEqual(['f']);
      // Who may restore or purge a row goes by its own space.
      expect(result.collectionsById.f.space_id).toBe('vault');
      expect(result.notesById.n.space_id).toBe('shared');
    } finally {
      Reflect.deleteProperty(window, '__TAURI_INTERNALS__');
    }
  });
  it('restores omitted default fields from compact tree note summaries', async () => {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {},
      configurable: true
    });
    const stamp = '2024-01-01T00:00:00Z';
    invoke.mockResolvedValue({
      collections: [],
      notes: [
        { id: 'n1', title: 'Minimal', created: stamp },
        {
          id: 'n2',
          title: 'Second',
          created: stamp,
          tags: ['alpha'],
          favourite: true
        }
      ]
    });
    try {
      const result = await loadTree();
      expect(result.notesById.n1).toEqual({
        id: 'n1',
        parent_collection_id: null,
        title: 'Minimal',
        position: 0,
        created: stamp,
        modified: stamp,
        tags: [],
        trashed: false,
        space_id: 'vault',
        favourite: false,
        pushed: false,
        note_kind: 'markdown'
      });
      expect(Object.isFrozen(result.notesById.n1.tags)).toBe(true);
      expect(result.notesById.n2.tags).toEqual(['alpha']);
      expect(result.notesById.n2.favourite).toBe(true);
    } finally {
      Reflect.deleteProperty(window, '__TAURI_INTERNALS__');
    }
  });
  it('rejects malformed snapshots instead of assigning an inconsistent tree', async () => {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {},
      configurable: true
    });
    invoke.mockResolvedValue({ collections: [], notes: null });
    try {
      await expect(loadTree()).rejects.toThrow(
        'tree collections and notes must be arrays'
      );
    } finally {
      Reflect.deleteProperty(window, '__TAURI_INTERNALS__');
    }
  });
});
