import { beforeEach, describe, expect, it, vi } from 'vitest';

const {
  createNoteIn,
  createCollectionIn,
  requestOpenNote,
  renderUserTemplateBody,
  templatesEnabled,
  noteDataLookup,
  ensureNoteLoaded,
  settingValues
} = vi.hoisted(() => ({
  createNoteIn: vi.fn(),
  createCollectionIn: vi.fn(),
  requestOpenNote: vi.fn(),
  renderUserTemplateBody: vi.fn(),
  templatesEnabled: { value: true },
  noteDataLookup: vi.fn(),
  ensureNoteLoaded: vi.fn(),
  settingValues: {} as Record<string, unknown>
}));
vi.mock('$lib/api/plugin-note-data', () => ({ noteDataLookup }));

vi.mock('$lib/stores/tree.svelte', async (original) => ({
  ...(await original<typeof import('$lib/stores/tree.svelte')>()),
  createNoteIn,
  createCollectionIn,
  ensureNoteLoaded
}));
vi.mock('$lib/stores/open-note-intent.svelte', () => ({ requestOpenNote }));
vi.mock('$lib/templates/user-templates', () => ({
  renderUserTemplateBody,
  templateTags: (id: string) => (id === 'tpl' ? ['daily'] : ['unexpected']),
  TEMPLATES_PLUGIN_ID: 'templates'
}));
const journal = {
  sectionId: 'journal',
  titleKey: 'settings.title',
  settings: [
    { id: 'folder', labelKey: 'settings.folder', type: 'folder' },
    { id: 'title', labelKey: 'settings.title', type: 'text' }
  ]
};
vi.mock('./registry.svelte', () => ({
  pluginById: (id: string) =>
    id === 'templates'
      ? { enabled: templatesEnabled.value }
      : id === 'p'
        ? {
            manifest: {
              contributes: {
                i18n: {
                  en: {
                    'settings.title': 'Journal',
                    'settings.folder': 'Daily notes folder'
                  }
                }
              }
            }
          }
        : undefined,
  noteKindIsAvailable: (kind: string) => !kind.startsWith('plugin.off.'),
  pluginSettingsSections: () => [{ pluginId: 'p', contribution: journal }]
}));
vi.mock('$lib/settings/store.svelte', async (original) => ({
  ...(await original<typeof import('$lib/settings/store.svelte')>()),
  getSettingValue: (id: string) => settingValues[id]
}));

import { tree } from '$lib/stores/tree.svelte';
import { openOrCreateNote } from './open-or-create';

// The real store, so liveness reads as it does in the app; the rows here
// carry only the fields this module reads.
const state = tree as unknown as {
  notesById: Record<string, unknown>;
  collectionsById: Record<string, unknown>;
};

function note(
  id: string,
  title: string,
  parent: string | null,
  over: Partial<{ trashed: boolean; note_kind: string }> = {}
) {
  return {
    id,
    title,
    parent_collection_id: parent,
    trashed: over.trashed ?? false,
    note_kind: over.note_kind ?? 'markdown'
  };
}

beforeEach(() => {
  for (const id of Object.keys(settingValues)) delete settingValues[id];
  state.notesById = {};
  state.collectionsById = { journal: { id: 'journal' } };
  createNoteIn.mockReset().mockResolvedValue('new-note');
  requestOpenNote.mockReset();
  renderUserTemplateBody.mockReset();
  templatesEnabled.value = true;
  noteDataLookup.mockReset().mockResolvedValue(null);
  ensureNoteLoaded.mockReset().mockResolvedValue(true);
  createCollectionIn
    .mockReset()
    .mockImplementation(async (parent: string | null, name: string) => {
      const id = `${parent}/${name}`;
      state.collectionsById[id] = {
        id,
        name,
        parent_collection_id: parent
      };
      return id;
    });
});

describe('openOrCreateNote', () => {
  it('opens the live note with that title in that folder', async () => {
    state.notesById = {
      elsewhere: note('elsewhere', '2026-11-23', null),
      trashed: note('trashed', '2026-11-23', 'journal', { trashed: true }),
      daily: note('daily', '2026-11-23', 'journal')
    };

    const id = await openOrCreateNote({
      title: '2026-11-23',
      parentId: 'journal'
    });

    expect(id).toBe('daily');
    expect(createNoteIn).not.toHaveBeenCalled();
    expect(requestOpenNote).toHaveBeenCalledWith('daily');
  });

  // Its tags argument is `[]`: a journal entry doesn't take the tag filter.
  it('creates a blank markdown note when there is none', async () => {
    await openOrCreateNote({ title: 'Day', parentId: 'journal' });

    expect(createNoteIn).toHaveBeenCalledWith(
      'journal',
      'Day',
      'markdown',
      undefined,
      [],
      undefined
    );
    expect(requestOpenNote).toHaveBeenCalledWith('new-note');
  });

  it('renders the template for the given day, titled as the new note', async () => {
    state.notesById = {
      tpl: note('tpl', 'Template', null, { note_kind: 'kanban' })
    };
    renderUserTemplateBody.mockResolvedValue('rendered');

    await openOrCreateNote({
      title: '2026-11-23',
      parentId: 'journal',
      template: { sourceNoteId: 'tpl', date: '2026-11-23' }
    });

    const [templateId, anchor, title] = renderUserTemplateBody.mock.calls[0];
    expect(templateId).toBe('tpl');
    expect(title).toBe('2026-11-23');
    expect([anchor.getFullYear(), anchor.getMonth(), anchor.getDate()]).toEqual(
      [2026, 10, 23]
    );
    expect(createNoteIn).toHaveBeenCalledWith(
      'journal',
      '2026-11-23',
      'kanban',
      'rendered',
      ['daily'],
      undefined,
      'tpl'
    );
  });

  it('creates a blank note when the template is gone', async () => {
    await openOrCreateNote({
      title: 'Day',
      parentId: null,
      template: { sourceNoteId: 'gone' }
    });

    expect(renderUserTemplateBody).not.toHaveBeenCalled();
    expect(createNoteIn).toHaveBeenCalledWith(
      null,
      'Day',
      'markdown',
      undefined,
      [],
      undefined
    );
  });

  it.each([
    ['the Templates plugin', false, 'markdown'],
    ["the template's own plugin", true, 'plugin.off.document']
  ])('creates a blank note when %s is off', async (_, enabled, note_kind) => {
    state.notesById = { tpl: note('tpl', 'Template', null, { note_kind }) };
    templatesEnabled.value = enabled;

    await openOrCreateNote({
      title: 'Day',
      parentId: null,
      template: { sourceNoteId: 'tpl' }
    });

    expect(renderUserTemplateBody).not.toHaveBeenCalled();
    expect(createNoteIn).toHaveBeenCalledWith(
      null,
      'Day',
      'markdown',
      undefined,
      [],
      undefined
    );
  });

  it('creates one note when the same note is asked for twice at once', async () => {
    const ids = await Promise.all([
      openOrCreateNote({ title: 'Day', parentId: 'journal' }),
      openOrCreateNote({ title: 'Day', parentId: 'journal' })
    ]);

    expect(ids).toEqual(['new-note', 'new-note']);
    expect(createNoteIn).toHaveBeenCalledTimes(1);
  });

  it('finds a marked note by its data, not by title', async () => {
    state.notesById = { titled: note('titled', 'Day', 'journal') };
    noteDataLookup.mockResolvedValue('marked');

    const id = await openOrCreateNote({
      pluginId: 'journal-plugin',
      title: 'Day',
      parentId: 'journal',
      data: { day: '2026-12-08' },
      match: 'day'
    });

    expect(id).toBe('marked');
    expect(noteDataLookup).toHaveBeenCalledWith(
      'journal-plugin',
      'day',
      '"2026-12-08"'
    );
    expect(createNoteIn).not.toHaveBeenCalled();
  });

  it('waits for the tree to have a marked note before opening it', async () => {
    // A sync brought the note in and the tree has not reloaded yet.
    noteDataLookup.mockResolvedValue('pulled');
    let loaded = (_: boolean) => {};
    let reached = () => {};
    const reloading = new Promise<void>((resolve) => (reached = resolve));
    ensureNoteLoaded.mockImplementation(() => {
      reached();
      return new Promise<boolean>((resolve) => (loaded = resolve));
    });

    const opening = openOrCreateNote({
      pluginId: 'journal-plugin',
      title: 'Day',
      parentId: 'journal',
      data: { day: '2026-12-08' },
      match: 'day'
    });
    await reloading;
    expect(ensureNoteLoaded).toHaveBeenCalledWith('pulled');
    expect(requestOpenNote).not.toHaveBeenCalled();
    loaded(true);
    await opening;

    expect(requestOpenNote).toHaveBeenCalledWith('pulled');
  });

  it('says so when a marked note is still not in the tree', async () => {
    noteDataLookup.mockResolvedValue('unreachable');
    ensureNoteLoaded.mockResolvedValue(false);

    await expect(
      openOrCreateNote({
        pluginId: 'journal-plugin',
        title: 'Day',
        parentId: 'journal',
        data: { day: '2026-12-08' },
        match: 'day'
      })
    ).rejects.toThrow("This note isn't available to you.");
    expect(requestOpenNote).not.toHaveBeenCalled();
  });

  it('creates the note with its data when no note is marked', async () => {
    state.notesById = { titled: note('titled', 'Day', 'journal') };

    await openOrCreateNote({
      pluginId: 'journal-plugin',
      title: 'Day',
      parentId: 'journal',
      data: { day: '2026-12-08', n: 1 },
      match: 'day'
    });

    expect(createNoteIn).toHaveBeenCalledWith(
      'journal',
      'Day',
      'markdown',
      undefined,
      [],
      {
        plugin_id: 'journal-plugin',
        entries: { day: '"2026-12-08"', n: '1' }
      }
    );
  });

  it('looks up and creates one marked note at a time', async () => {
    let made: string | null = null;
    let finish = () => {};
    let creating = () => {};
    const created = new Promise<void>((resolve) => (creating = resolve));
    noteDataLookup.mockImplementation(async () => made);
    createNoteIn.mockImplementation(
      () =>
        new Promise<string>((resolve) => {
          finish = () => resolve((made = 'new-note'));
          creating();
        })
    );
    const ask = () =>
      openOrCreateNote({
        pluginId: 'p',
        title: 'Day',
        parentId: null,
        data: { day: 'd' },
        match: 'day'
      });

    const first = ask();
    await created;
    // Asked again while the first is still creating it: it waits for that
    // one instead of looking up on its own.
    const second = ask();
    finish();
    expect(await Promise.all([first, second])).toEqual([
      'new-note',
      'new-note'
    ]);
    expect(noteDataLookup).toHaveBeenCalledTimes(1);
    expect(await ask()).toBe('new-note');
    expect(createNoteIn).toHaveBeenCalledTimes(1);
  });

  it('refuses a marked note in a folder shared with this account', async () => {
    state.collectionsById = {
      theirs: {
        id: 'theirs',
        parent_collection_id: null,
        shared_role: 'read_write'
      }
    };
    await expect(
      openOrCreateNote({
        pluginId: 'p',
        title: 'Day',
        parentId: 'theirs',
        data: { day: 'd' },
        match: 'day'
      })
    ).rejects.toThrow(/shared with you/);
    expect(createNoteIn).not.toHaveBeenCalled();

    // A marked note of this account's own still opens.
    noteDataLookup.mockResolvedValue('mine');
    expect(
      await openOrCreateNote({
        pluginId: 'p',
        title: 'Day',
        parentId: 'theirs',
        data: { day: 'd' },
        match: 'day'
      })
    ).toBe('mine');
  });

  it('files a new marked note in its folders, making the missing ones once', async () => {
    state.collectionsById = {
      journal: { id: 'journal', parent_collection_id: null },
      y: { id: 'y', name: '2026', parent_collection_id: 'journal' }
    };
    const day = (date: string) =>
      openOrCreateNote({
        pluginId: 'p',
        title: date,
        parentId: 'journal',
        data: { day: date },
        match: 'day',
        folders: ['2026', '12-Dec']
      });

    await Promise.all([day('2026-12-08'), day('2026-12-09')]);
    expect(createCollectionIn.mock.calls).toEqual([['y', '12-Dec']]);
    expect(createNoteIn.mock.calls.map((call) => call[0])).toEqual([
      'y/12-Dec',
      'y/12-Dec'
    ]);
  });

  it('does not file a marked note in a same-named folder shared with you', async () => {
    state.collectionsById = {
      theirs: {
        id: 'theirs',
        name: '2026',
        parent_collection_id: null,
        shared_role: 'read_write'
      }
    };
    await openOrCreateNote({
      pluginId: 'p',
      title: '2026-12-08',
      parentId: null,
      data: { day: '2026-12-08' },
      match: 'day',
      folders: ['2026']
    });
    expect(createCollectionIn).toHaveBeenCalledWith(null, '2026');
    expect(createNoteIn.mock.calls[0][0]).toBe('null/2026');
  });

  // A folder deleted for good on another device leaves no record here, so
  // its setting stays chosen and reads as not available.
  it('names the folder setting to fix when its folder is not available', async () => {
    settingValues['plugins.p.folder'] = 'gone';
    const day = openOrCreateNote({
      pluginId: 'p',
      title: '2026-12-12',
      parentId: 'gone',
      data: { day: '2026-12-12' },
      match: 'day',
      folders: ['2026']
    });

    await expect(day).rejects.toThrow(/Daily notes folder.*Journal settings/);
    expect(createCollectionIn).not.toHaveBeenCalled();
    expect(createNoteIn).not.toHaveBeenCalled();
  });

  it('says the folder is not available when no folder setting names it', async () => {
    settingValues['plugins.p.title'] = 'gone';
    await expect(
      openOrCreateNote({ pluginId: 'p', title: 'Day', parentId: 'gone' })
    ).rejects.toThrow('The folder for this note is not available.');
    expect(createNoteIn).not.toHaveBeenCalled();
  });
});
