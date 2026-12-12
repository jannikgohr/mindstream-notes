import { beforeEach, describe, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';

const {
  tree,
  allTagsInUse,
  ALL_SETTINGS,
  getSettingValue,
  setSettingValue,
  pluginSettingsSections,
  isDeletedNote
} = vi.hoisted(() => ({
  tree: {
    ready: true,
    error: null as string | null,
    collectionsById: {} as Record<
      string,
      { name: string; parent_collection_id: string | null; trashed?: boolean }
    >,
    notesById: {} as Record<
      string,
      {
        id: string;
        title: string;
        trashed: boolean;
        parent_collection_id: string | null;
      }
    >,
    live: new Set<string>(),
    isLive(id: string): boolean {
      return this.live.has(id);
    }
  },
  allTagsInUse: vi.fn(() => [] as string[]),
  ALL_SETTINGS: [] as unknown[],
  getSettingValue: vi.fn(),
  setSettingValue: vi.fn(() => Promise.resolve()),
  pluginSettingsSections: vi.fn(() => [] as unknown[]),
  isDeletedNote: vi.fn((_id: string): boolean | null => false)
}));

vi.mock('$lib/stores/tree.svelte', () => ({
  tree,
  allTagsInUse
}));
vi.mock('./store.svelte', () => ({
  ALL_SETTINGS,
  getSettingValue,
  setSettingValue
}));
vi.mock('$lib/plugins/registry.svelte', () => ({ pluginSettingsSections }));
vi.mock('$lib/stores/deleted-notes.svelte', () => ({ isDeletedNote }));

import {
  folderOptions,
  noteOptions,
  startPickerSettingPruning,
  tagOptions
} from './pickers.svelte';

beforeEach(() => {
  tree.ready = true;
  tree.error = null;
  tree.live = new Set(['root', 'child', 'live']);
  tree.collectionsById = {
    root: { name: 'Root', parent_collection_id: null },
    child: { name: 'Child', parent_collection_id: 'root' },
    trash: { name: 'Trash', parent_collection_id: null, trashed: true },
    gone: { name: 'Gone', parent_collection_id: 'trash' }
  };
  tree.notesById = {
    live: {
      id: 'live',
      title: 'Daily',
      trashed: false,
      parent_collection_id: 'child'
    },
    binned: {
      id: 'binned',
      title: 'Old',
      trashed: false,
      parent_collection_id: 'gone'
    }
  };
  allTagsInUse.mockReturnValue(['alpha', 'beta']);
  ALL_SETTINGS.length = 0;
  getSettingValue.mockReset();
  setSettingValue.mockReset().mockResolvedValue(undefined);
  pluginSettingsSections.mockReset().mockReturnValue([]);
  isDeletedNote.mockReset().mockReturnValue(false);
});

describe('folderOptions', () => {
  it('lists live folders with hierarchical labels, excluding trashed ones', () => {
    const options = folderOptions();
    const labels = options.map((o) => o.label);
    expect(labels).toContain('Root');
    expect(labels).toContain('Root / Child');
    // The picker shortens the parent path first, so it needs the parts.
    expect(options.find((o) => o.label === 'Root / Child')).toMatchObject({
      parent: 'Root',
      name: 'Child'
    });
    expect(options.find((o) => o.label === 'Root')).not.toHaveProperty(
      'parent'
    );
    // Trash and its descendants are excluded.
    expect(options.some((o) => o.value === 'trash')).toBe(false);
    expect(options.some((o) => o.value === 'gone')).toBe(false);
    // Sorted by path.
    expect(labels).toEqual([...labels].sort((a, b) => a.localeCompare(b)));
  });
});

describe('chosen target not in the tree', () => {
  it('is listed as unavailable, so the picker shows it is set', () => {
    expect(folderOptions('elsewhere').at(-1)).toEqual({
      value: 'elsewhere',
      label: 'Folder not available'
    });
    expect(noteOptions('elsewhere').at(-1)).toEqual({
      value: 'elsewhere',
      label: 'Note not available'
    });
    expect(folderOptions('root')).toHaveLength(2);
    expect(noteOptions('live')).toHaveLength(1);
    expect(noteOptions('')).toHaveLength(1);
  });
});

describe('noteOptions', () => {
  it('lists notes outside the trash under their folder path', () => {
    expect(noteOptions()).toEqual([
      {
        value: 'live',
        label: 'Root / Child / Daily',
        parent: 'Root / Child',
        name: 'Daily'
      }
    ]);
  });
});

describe('tagOptions', () => {
  it('maps tags-in-use to picker items', () => {
    expect(tagOptions()).toEqual([
      { value: 'alpha', label: 'alpha' },
      { value: 'beta', label: 'beta' }
    ]);
  });

  it('lists a chosen tag no note carries, so the picker can show it', () => {
    expect(tagOptions('template')).toEqual([
      { value: 'alpha', label: 'alpha' },
      { value: 'beta', label: 'beta' },
      { value: 'template', label: 'template' }
    ]);
    expect(tagOptions('alpha')).toHaveLength(2);
  });
});

describe('startPickerSettingPruning', () => {
  it('clears a folder setting whose target was trashed/deleted', () => {
    ALL_SETTINGS.push({ id: 'default-folder', type: 'folder' });
    getSettingValue.mockReturnValue('gone'); // under trash → orphaned
    const stop = startPickerSettingPruning();
    flushSync();
    expect(setSettingValue).toHaveBeenCalledWith('default-folder', '');
    stop();
  });

  it('keeps a tag setting while no note carries the tag', () => {
    // The only note tagged `template` went to the trash, or the tag was taken
    // off it for a while. Tagging a note again brings the choice back.
    pluginSettingsSections.mockReturnValue([
      {
        pluginId: 'com.x',
        contribution: { settings: [{ id: 'source-tag', type: 'tag' }] }
      }
    ]);
    getSettingValue.mockReturnValue('template');
    const stop = startPickerSettingPruning();
    flushSync();
    expect(setSettingValue).not.toHaveBeenCalled();
    stop();
  });

  it('clears a note setting whose note went to the trash, keeps a live one', () => {
    ALL_SETTINGS.push(
      { id: 'binned-note', type: 'note' },
      { id: 'live-note', type: 'note' }
    );
    getSettingValue.mockImplementation((id: string) =>
      id === 'binned-note' ? 'binned' : 'live'
    );
    const stop = startPickerSettingPruning();
    flushSync();
    expect(setSettingValue).toHaveBeenCalledWith('binned-note', '');
    expect(setSettingValue).not.toHaveBeenCalledWith('live-note', '');
    stop();
  });

  it('keeps a folder or note setting whose target is not in the tree', () => {
    // A share lost for a while takes its rows out of the tree. They come back
    // under the same ids when it returns, and the setting with them.
    ALL_SETTINGS.push(
      { id: 'default-folder', type: 'folder' },
      { id: 'template', type: 'note' }
    );
    getSettingValue.mockImplementation((id: string) =>
      id === 'default-folder' ? 'shared-folder' : 'shared-note'
    );
    const stop = startPickerSettingPruning();
    flushSync();
    expect(setSettingValue).not.toHaveBeenCalled();
    stop();
  });

  it('clears a note setting whose missing note is recorded as deleted', () => {
    ALL_SETTINGS.push(
      { id: 'deleted-note', type: 'note' },
      { id: 'unknown-note', type: 'note' }
    );
    getSettingValue.mockImplementation((id: string) =>
      id === 'deleted-note' ? 'purged' : 'unasked'
    );
    isDeletedNote.mockImplementation((id: string) =>
      id === 'purged' ? true : null
    );
    const stop = startPickerSettingPruning();
    flushSync();
    expect(setSettingValue).toHaveBeenCalledWith('deleted-note', '');
    expect(setSettingValue).not.toHaveBeenCalledWith('unknown-note', '');
    stop();
  });

  it('keeps every value when the tree failed to load', () => {
    // A second browser tab cannot open the vault: its tree is ready but empty.
    tree.error = 'The vault is open in another tab';
    tree.collectionsById = {};
    tree.notesById = {};
    ALL_SETTINGS.push({ id: 'default-folder', type: 'folder' });
    pluginSettingsSections.mockReturnValue([
      {
        pluginId: 'com.x',
        contribution: { settings: [{ id: 'template', type: 'note' }] }
      }
    ]);
    getSettingValue.mockReturnValue('root');
    const stop = startPickerSettingPruning();
    flushSync();
    expect(setSettingValue).not.toHaveBeenCalled();
    stop();
  });

  it('does nothing before the tree is ready', () => {
    tree.ready = false;
    ALL_SETTINGS.push({ id: 'default-folder', type: 'folder' });
    getSettingValue.mockReturnValue('gone');
    const stop = startPickerSettingPruning();
    flushSync();
    expect(setSettingValue).not.toHaveBeenCalled();
    stop();
  });
});
