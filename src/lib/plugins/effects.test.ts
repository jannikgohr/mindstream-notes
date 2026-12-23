import { beforeEach, describe, expect, it, vi } from 'vitest';

const h = vi.hoisted(() => ({
  runScript:
    vi.fn<(id: string, ex: string, input: unknown) => Promise<unknown>>(),
  createNoteIn: vi.fn(async () => 'note-new'),
  requestOpenNote: vi.fn(),
  insertMarkdown: vi.fn(),
  createNoteFromNote: vi.fn(async () => 'note-copy'),
  pushToast: vi.fn(),
  openPluginMenu: vi.fn(),
  openTabView: vi.fn(),
  settings: {} as Record<string, unknown>,
  // plugin id -> granted permissions
  perms: {} as Record<string, string[]>,
  // stored note_kind string -> owning plugin ref (undefined = unknown kind)
  noteKinds: {} as Record<
    string,
    | {
        pluginId: string;
        contribution?: { icon?: string };
      }
    | undefined
  >
}));

vi.mock('$lib/api/plugins', () => ({ pluginsRunScript: h.runScript }));
// The app path. `run-script.test.ts` runs plugins the browser way.
vi.mock('$lib/api/core', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/api/core')>()),
  isTauri: () => true
}));
vi.mock('$lib/stores/tree.svelte', () => ({
  createNoteIn: h.createNoteIn,
  tree: {
    collectionsById: {
      f1: { id: 'f1', name: 'Work', parent_collection_id: null }
    },
    notesById: {
      n1: { note_kind: 'kanban' },
      typst: { note_kind: 'plugin.com.x.typst' }
    },
    isLive: (id: string) => id === 'f1'
  }
}));
vi.mock('$lib/stores/open-note-intent.svelte', () => ({
  requestOpenNote: h.requestOpenNote
}));
vi.mock('$lib/hotkeys', () => ({
  insertMarkdownIntoActiveNote: h.insertMarkdown
}));
vi.mock('$lib/templates/user-templates', () => ({
  createNoteFromNote: h.createNoteFromNote,
  TEMPLATES_PLUGIN_ID: 'com.mindstream.templates.core'
}));
vi.mock('$lib/components/toast.svelte', () => ({ pushToast: h.pushToast }));
vi.mock('$lib/settings/store.svelte', () => ({
  getSettingValue: (key: string) =>
    key in h.settings ? h.settings[key] : `val:${key}`
}));
vi.mock('$lib/settings/i18n.svelte', () => ({
  get i18n() {
    return { language: 'en' };
  }
}));
vi.mock('$lib/state.svelte', () => ({ ui: { activeNoteId: 'active-1' } }));
vi.mock('./plugin-menu.svelte', () => ({ openPluginMenu: h.openPluginMenu }));
vi.mock('./registry.svelte', () => ({
  pluginById: (id: string) => ({
    // The registry carries the *granted* permissions from the backend record,
    // which is what the frontend checks — the manifest only says what was asked
    // for, and a gated update can ask for more than it holds.
    granted: h.perms[id] ?? [],
    manifest: {
      permissions: h.perms[id] ?? [],
      contributes: {
        settings: [
          {
            sectionId: 's',
            titleKey: 't',
            settings: [{ id: 'source-folder' }]
          }
        ]
      }
    }
  }),
  noteKindIsAvailable: (noteKind: string) =>
    !noteKind.startsWith('plugin.') || !!h.noteKinds[noteKind],
  pluginNoteKind: (noteKind: string) => h.noteKinds[noteKind],
  pluginTabView: (pluginId: string, viewId: string) =>
    viewId === 'graph' ? { pluginId, view: { id: viewId } } : undefined
}));
vi.mock('./tab-views', () => ({ openTabView: h.openTabView }));

import {
  menuItemFromPluginEffect,
  parsePluginEffect,
  runPluginButton,
  runPluginEffect
} from './effects';
import { buildPluginContext } from './plugin-ctx';

beforeEach(() => {
  vi.clearAllMocks();
  h.perms = {};
  h.noteKinds = {};
  h.settings = {};
});

describe('parsePluginEffect', () => {
  it('accepts the known variants', () => {
    expect(parsePluginEffect({ effect: 'none' })).toEqual({ effect: 'none' });
    expect(
      parsePluginEffect({ effect: 'createNote', title: 'T', body: 'B' })
    ).toEqual({ effect: 'createNote', title: 'T', body: 'B', parentId: null });
    expect(
      parsePluginEffect({ effect: 'createNoteFromNote', sourceNoteId: 'n1' })
    ).toEqual({
      effect: 'createNoteFromNote',
      sourceNoteId: 'n1',
      parentId: null
    });
  });

  it('rejects malformed effects', () => {
    expect(parsePluginEffect(null)).toBeNull();
    expect(parsePluginEffect({ effect: 'nope' })).toBeNull();
    expect(parsePluginEffect({ effect: 'createNote', title: 'T' })).toBeNull();
    expect(parsePluginEffect({ effect: 'toast' })).toBeNull();
  });

  it('carries a plugin note kind through createNote', () => {
    expect(
      parsePluginEffect({
        effect: 'createNote',
        title: 'T',
        body: 'B',
        noteKind: 'plugin.com.x.typst',
        parentId: 'f1'
      })
    ).toEqual({
      effect: 'createNote',
      title: 'T',
      body: 'B',
      noteKind: 'plugin.com.x.typst',
      parentId: 'f1'
    });
  });

  it('parses openNote and openOrCreateNote, dropping a bad template', () => {
    expect(parsePluginEffect({ effect: 'openNote', noteId: 'n1' })).toEqual({
      effect: 'openNote',
      noteId: 'n1'
    });
    expect(
      parsePluginEffect({ effect: 'openNote', noteId: 'n1', preview: true })
    ).toEqual({ effect: 'openNote', noteId: 'n1', preview: true });
    expect(
      parsePluginEffect({
        effect: 'openOrCreateNote',
        title: '2026-11-23',
        parentId: 'f1',
        template: { sourceNoteId: 'tpl', date: '2026-11-23', extra: 1 }
      })
    ).toEqual({
      effect: 'openOrCreateNote',
      title: '2026-11-23',
      parentId: 'f1',
      template: { sourceNoteId: 'tpl', date: '2026-11-23' }
    });
    expect(
      parsePluginEffect({ effect: 'openOrCreateNote', title: ' ' })
    ).toBeNull();
    expect(
      parsePluginEffect({
        effect: 'openOrCreateNote',
        title: 'T',
        template: { date: '2026-11-23' }
      })
    ).toBeNull();
    expect(
      parsePluginEffect({
        effect: 'openOrCreateNote',
        title: 'T',
        data: { day: '2026-11-23' },
        match: 'day'
      })
    ).toEqual({
      effect: 'openOrCreateNote',
      title: 'T',
      parentId: null,
      data: { day: '2026-11-23' },
      match: 'day'
    });
    expect(
      parsePluginEffect({
        effect: 'openOrCreateNote',
        title: 'T',
        data: { day: 'd' },
        match: 'day',
        folders: ['2026', '12-Dec']
      })
    ).toMatchObject({ folders: ['2026', '12-Dec'] });
    for (const bad of [
      { folders: ['2026'] },
      { data: { day: 'd' }, match: 'day', folders: ['2026', ' '] },
      { data: { day: 'd' }, match: 'day', folders: '2026' },
      { data: ['x'] },
      { data: null },
      { match: 'day' },
      { data: { day: 'd' }, match: 'other' }
    ])
      expect(
        parsePluginEffect({ effect: 'openOrCreateNote', title: 'T', ...bad })
      ).toBeNull();
  });

  it('parses insertMarkdown and rejects it without a string', () => {
    expect(
      parsePluginEffect({ effect: 'insertMarkdown', markdown: '# hi' })
    ).toEqual({ effect: 'insertMarkdown', markdown: '# hi' });
    expect(parsePluginEffect({ effect: 'insertMarkdown' })).toBeNull();
  });

  it('parses an openMenu recursively, dropping bad items', () => {
    const parsed = parsePluginEffect({
      effect: 'openMenu',
      items: [
        {
          label: 'A',
          run: { effect: 'createNoteFromNote', sourceNoteId: 'n1' }
        },
        { label: 'bad', run: { effect: 'garbage' } },
        { notALabel: true }
      ]
    });
    expect(parsed).toEqual({
      effect: 'openMenu',
      items: [
        {
          label: 'A',
          run: {
            effect: 'createNoteFromNote',
            sourceNoteId: 'n1',
            parentId: null
          }
        }
      ]
    });
  });
});

describe('runPluginEffect', () => {
  it('gates note creation on notes.create', async () => {
    await expect(
      runPluginEffect('p1', { effect: 'createNote', title: 'T', body: 'B' })
    ).rejects.toThrow(/notes\.create/);
    expect(h.createNoteIn).not.toHaveBeenCalled();

    h.perms.p1 = ['notes.create'];
    await runPluginEffect('p1', {
      effect: 'createNote',
      title: 'T',
      body: 'B'
    });
    expect(h.createNoteIn).toHaveBeenCalledWith(null, 'T', 'markdown', 'B');
    expect(h.requestOpenNote).toHaveBeenCalledWith('note-new');
  });

  it('gates openNote on notes.read and openOrCreateNote on notes.create', async () => {
    await expect(
      runPluginEffect('p1', { effect: 'openNote', noteId: 'n1' })
    ).rejects.toThrow(/notes\.read/);
    await expect(
      runPluginEffect('p1', { effect: 'openOrCreateNote', title: 'Day' })
    ).rejects.toThrow(/notes\.create/);
    expect(h.requestOpenNote).not.toHaveBeenCalled();

    h.perms.p1 = ['notes.read', 'notes.create'];
    await runPluginEffect('p1', { effect: 'openNote', noteId: 'n1' });
    expect(h.requestOpenNote).toHaveBeenCalledWith('n1', {
      preview: undefined
    });
    await runPluginEffect(
      'p1',
      { effect: 'openOrCreateNote', title: 'Day' },
      undefined,
      { defaultParentId: 'f1' }
    );
    expect(h.createNoteIn).toHaveBeenCalledWith(
      'f1',
      'Day',
      'markdown',
      undefined,
      [],
      undefined
    );

    await expect(
      runPluginEffect('p1', {
        effect: 'openOrCreateNote',
        title: 'Day',
        data: { day: '2026-12-08' }
      })
    ).rejects.toThrow(/noteData\.write/);
  });

  // A sync or another window can make the note after the tree last loaded;
  // the layout that opens it reloads the tree or says it is not available.
  it('asks to open a note the tree has not loaded yet', async () => {
    h.perms.p1 = ['notes.read'];
    await runPluginEffect('p1', { effect: 'openNote', noteId: 'unseen' });
    expect(h.requestOpenNote).toHaveBeenCalledWith('unseen', {
      preview: undefined
    });
  });

  it('opens only a tab view the plugin itself contributes', async () => {
    expect(
      parsePluginEffect({ effect: 'openTabView', viewId: 'graph' })
    ).toEqual({ effect: 'openTabView', viewId: 'graph' });
    expect(parsePluginEffect({ effect: 'openTabView' })).toBeNull();
    await runPluginEffect('p1', { effect: 'openTabView', viewId: 'graph' });
    expect(h.openTabView).toHaveBeenCalledWith('p1', 'graph');
    await expect(
      runPluginEffect('p1', { effect: 'openTabView', viewId: 'other' })
    ).rejects.toThrow(/no tab view "other"/);
  });

  it('runs toast + insertMarkdown without a permission', async () => {
    await runPluginEffect('p1', {
      effect: 'toast',
      message: 'hi',
      kind: 'error'
    });
    expect(h.pushToast).toHaveBeenCalledWith('hi', { variant: 'error' });
    await runPluginEffect('p1', { effect: 'insertMarkdown', markdown: '# x' });
    expect(h.insertMarkdown).toHaveBeenCalledWith('# x');
  });

  it('the "none" effect is a no-op', async () => {
    await expect(
      runPluginEffect('p1', { effect: 'none' })
    ).resolves.toBeUndefined();
    expect(h.createNoteIn).not.toHaveBeenCalled();
    expect(h.pushToast).not.toHaveBeenCalled();
  });

  it('creates a plugin-owned note kind the plugin actually contributes', async () => {
    h.perms.p1 = ['notes.create'];
    h.noteKinds['plugin.p1.typst'] = { pluginId: 'p1' };

    await runPluginEffect('p1', {
      effect: 'createNote',
      title: 'Doc',
      body: 'x',
      noteKind: 'plugin.p1.typst',
      parentId: 'f1'
    });

    expect(h.createNoteIn).toHaveBeenCalledWith(
      'f1',
      'Doc',
      'plugin.p1.typst',
      'x'
    );
  });

  it('refuses a note kind the plugin does not own', async () => {
    h.perms.p1 = ['notes.create'];
    // Owned by a different plugin — requireCreateKind must reject it.
    h.noteKinds['plugin.other.kind'] = { pluginId: 'other' };

    await expect(
      runPluginEffect('p1', {
        effect: 'createNote',
        title: 'T',
        body: 'B',
        noteKind: 'plugin.other.kind'
      })
    ).rejects.toThrow(/unsupported note kind/);
    expect(h.createNoteIn).not.toHaveBeenCalled();
  });

  it('openMenu opens a menu whose items run their nested effect', async () => {
    h.perms.p1 = ['notes.create'];
    await runPluginEffect(
      'p1',
      {
        effect: 'openMenu',
        items: [
          {
            label: 'Daily',
            run: { effect: 'createNoteFromNote', sourceNoteId: 'n1' }
          }
        ]
      },
      { x: 10, y: 20 }
    );
    expect(h.openPluginMenu).toHaveBeenCalledTimes(1);
    const [x, y, items] = h.openPluginMenu.mock.calls[0];
    expect([x, y]).toEqual([10, 20]);
    await items[0].onSelect();
    expect(h.createNoteFromNote).toHaveBeenCalledWith('n1', null, {
      open: true
    });
  });

  it('leaves a note made from a note closed when the plugin is set to', async () => {
    h.perms.p1 = ['notes.create'];
    h.settings['plugins.p1.open-on-create'] = false;
    await runPluginEffect('p1', {
      effect: 'createNoteFromNote',
      sourceNoteId: 'n1'
    });
    expect(h.createNoteFromNote).toHaveBeenCalledWith('n1', null, {
      open: false
    });
  });

  it('tells the host when an item of the menu is picked', async () => {
    h.perms.p1 = ['notes.create'];
    const onPick = vi.fn();
    await runPluginEffect(
      'p1',
      {
        effect: 'openMenu',
        items: [
          {
            label: 'Daily',
            run: { effect: 'createNoteFromNote', sourceNoteId: 'n1' }
          }
        ]
      },
      { x: 10, y: 20 },
      { onPick }
    );
    expect(onPick).not.toHaveBeenCalled();
    const [, , items] = h.openPluginMenu.mock.calls[0];
    await items[0].onSelect();
    expect(onPick).toHaveBeenCalledTimes(1);
    expect(h.createNoteFromNote).toHaveBeenCalledWith('n1', null, {
      open: true
    });
  });

  it('shows a failed menu pick as an error toast', async () => {
    h.perms.p1 = ['notes.create'];
    h.createNoteFromNote.mockRejectedValueOnce(
      new Error('date shift is out of range')
    );
    const item = menuItemFromPluginEffect('p1', 'templates', 'From template', {
      effect: 'openMenu',
      items: [
        {
          label: 'Bad',
          run: { effect: 'createNoteFromNote', sourceNoteId: 'n1' }
        }
      ]
    });
    await item.children?.[0]?.onSelect?.();
    expect(h.pushToast).toHaveBeenCalledWith('date shift is out of range', {
      variant: 'error'
    });
  });

  it('leaves out copies of a note whose plugin is turned off', () => {
    const copies = () =>
      menuItemFromPluginEffect('p1', 'templates', 'New from template', {
        effect: 'openMenu',
        items: [
          {
            label: 'Board',
            run: { effect: 'createNoteFromNote', sourceNoteId: 'n1' }
          },
          {
            label: 'Document',
            run: { effect: 'createNoteFromNote', sourceNoteId: 'typst' }
          },
          {
            label: 'More documents',
            run: {
              effect: 'openMenu',
              items: [
                {
                  label: 'Document',
                  run: { effect: 'createNoteFromNote', sourceNoteId: 'typst' }
                }
              ]
            }
          }
        ]
      }).children?.map((child) => child.label);
    expect(copies()).toEqual(['Board']);
    h.noteKinds['plugin.com.x.typst'] = { pluginId: 'com.x' };
    expect(copies()).toEqual(['Board', 'Document', 'More documents']);
  });

  it('converts openMenu effects into submenu items with inherited defaults', async () => {
    h.perms.p1 = ['notes.create'];
    h.noteKinds.kanban = {
      pluginId: 'p1',
      contribution: { icon: 'icons/kanban.svg' }
    };
    h.noteKinds.markdown = {
      pluginId: 'p1',
      contribution: { icon: 'icons/markdown.svg' }
    };
    const item = menuItemFromPluginEffect(
      'p1',
      'templates',
      'New from template',
      {
        effect: 'openMenu',
        items: [
          {
            label: 'Daily',
            run: { effect: 'createNoteFromNote', sourceNoteId: 'n1' }
          },
          {
            label: 'Blank',
            run: { effect: 'createNote', title: 'Blank', body: '' }
          },
          {
            label: 'Notify',
            run: { effect: 'toast', message: 'Ready' }
          }
        ]
      },
      undefined,
      { defaultParentId: 'folder-1' }
    );

    expect(item.children?.map((child) => child.label)).toEqual([
      'Daily',
      'Blank',
      'Notify'
    ]);
    expect(item.children?.[0]?.noteKind).toBe('kanban');
    expect(item.children?.[0]?.pluginIcon).toEqual({
      pluginId: 'p1',
      file: 'icons/kanban.svg'
    });
    expect(item.children?.[1]?.noteKind).toBe('markdown');
    expect(item.children?.[1]?.pluginIcon).toEqual({
      pluginId: 'p1',
      file: 'icons/markdown.svg'
    });
    expect(item.children?.[2]?.noteKind).toBeUndefined();
    expect(item.children?.[2]?.pluginIcon).toBeUndefined();
    item.children?.[0]?.onSelect?.();
    expect(h.createNoteFromNote).toHaveBeenCalledWith('n1', 'folder-1', {
      open: true
    });
  });

  it('turns a terminal effect into a leaf whose onSelect performs it', async () => {
    const item = menuItemFromPluginEffect('p1', 'toast-id', 'Say hi', {
      effect: 'toast',
      message: 'hello',
      kind: 'info'
    });

    expect(item.children).toBeUndefined();
    expect(item.label).toBe('Say hi');
    item.onSelect?.();
    // onSelect fire-and-forgets runPluginEffect; let the microtask settle.
    await Promise.resolve();
    expect(h.pushToast).toHaveBeenCalledWith('hello', { variant: 'info' });
  });
});

describe('buildPluginContext', () => {
  it('carries only the state the backend cannot see for itself', () => {
    const ctx = buildPluginContext() as Record<string, any>;
    expect(ctx.activeNoteId).toBe('active-1');
    expect(ctx.locale).toBe('en');
  });

  it('leaves settings, folders and the clock to the backend', () => {
    // These used to be assembled here and passed down, which is what made a UI
    // action the only thing that could ever invoke a plugin — nothing else
    // could build the argument. The backend supplies them now: settings from
    // the database, folders gated on notes.read, the clock from the host. Its
    // values win on a collision, so sending them from here would be at best
    // redundant and at worst a way to influence what a script is told.
    const ctx = buildPluginContext() as Record<string, any>;
    expect(ctx).not.toHaveProperty('settings');
    expect(ctx).not.toHaveProperty('folders');
    expect(ctx).not.toHaveProperty('now');
  });
});

describe('runPluginButton', () => {
  const button = {
    id: 'b',
    location: 'file-tree' as const,
    labelKey: 'k',
    icon: 'i.svg',
    action: { type: 'script' as const, export: 'run' }
  };

  it('runs the script and performs the returned effect', async () => {
    h.runScript.mockResolvedValue({ effect: 'toast', message: 'done' });
    await runPluginButton('p1', button);
    expect(h.runScript).toHaveBeenCalledWith('p1', 'run', expect.any(Object));
    expect(h.pushToast).toHaveBeenCalledWith('done', { variant: 'info' });
  });

  it('logs and swallows an invalid effect / a thrown script', async () => {
    h.runScript.mockResolvedValue({ effect: 'garbage' });
    await expect(runPluginButton('p1', button)).resolves.toBeUndefined();
    h.runScript.mockRejectedValue(new Error('no runtime'));
    await expect(runPluginButton('p1', button)).resolves.toBeUndefined();
  });

  it('does nothing for a non-script button action', async () => {
    const spy = vi.spyOn(console, 'error').mockImplementation(() => {});
    const insertButton = {
      id: 'ins',
      location: 'note-editor' as const,
      labelKey: 'k',
      icon: 'i.svg',
      action: { type: 'insertText' as const, text: 'x' }
    };

    // A non-script action can't produce a backend effect, so the button
    // runs no script and performs nothing.
    await expect(
      runPluginButton('p1', insertButton as never)
    ).resolves.toBeUndefined();
    expect(h.runScript).not.toHaveBeenCalled();
    expect(spy).toHaveBeenCalledWith(
      '[plugins] toolbar button is not a script action',
      'p1',
      'ins'
    );
  });
});
