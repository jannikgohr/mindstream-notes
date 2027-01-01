import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createMenuBuilder, type MenuBuildContext } from './file-explorer-menu';
import type { MenuItem } from './context-menu-types';
import { authSession } from '$lib/api/auth.svelte';
import type { Collection, NoteSummary } from '$lib/api';
import {
  moveCollectionTo,
  moveManyTo,
  moveNoteTo,
  tree
} from '$lib/stores/tree.svelte';
import { closeJoinLinkDialog, joinLinkDialog } from './join-link-dialog.svelte';
import { closeCollectionShareDialog, shareDialog } from './share-dialog.svelte';
import {
  registerPlugin,
  resetPluginRegistry
} from '$lib/plugins/registry.svelte';

const pluginApi = vi.hoisted(() => ({
  runScript:
    vi.fn<
      (id: string, exportName: string, input: unknown) => Promise<unknown>
    >()
}));

vi.mock('$lib/api/plugins', () => ({
  pluginsRunScript: pluginApi.runScript
}));
// The app path. `run-script.test.ts` runs plugins the browser way.
vi.mock('$lib/api/core', async (orig) => ({
  ...(await orig<typeof import('$lib/api/core')>()),
  isTauri: () => true
}));

const confirmMock = vi.hoisted(() => vi.fn());
vi.mock('./confirm-dialog.svelte', () => ({ confirm: confirmMock }));

// The batch-action handlers fire-and-forget these mutators; stub them so
// invoking an onSelect in a test doesn't leave a floating rejection (the real
// ones need a live vault). The reactive `tree` object is kept real.
vi.mock('$lib/stores/tree.svelte', async (orig) => ({
  ...(await orig<typeof import('$lib/stores/tree.svelte')>()),
  moveManyTo: vi.fn(() => Promise.resolve()),
  moveNoteTo: vi.fn(() => Promise.resolve()),
  moveCollectionTo: vi.fn(() => Promise.resolve()),
  purgeMany: vi.fn(() => Promise.resolve()),
  restoreMany: vi.fn(() => Promise.resolve()),
  trashMany: vi.fn(() => Promise.resolve())
}));

function context(overrides: Partial<MenuBuildContext> = {}): MenuBuildContext {
  return {
    source: 'home',
    canCreate: true,
    canReorganize: true,
    emptyTrashPending: false,
    trashItemCount: 0,
    trashScope: 'vault',
    isSharedAnchor: () => false,
    sharedItemEditable: () => true,
    startDraft: () => {},
    startPluginTemplateDraft: () => {},
    startPdfImport: () => {},
    convertPdfNote: async () => {},
    startRename: () => {},
    startEmptyTrash: async () => {},
    leaveShared: async () => {},
    stopSharing: async () => {},
    runNoteExporter: async () => {},
    onOpenNote: () => {},
    ...overrides
  };
}

function labels(items: (MenuItem | 'separator')[]): string[] {
  return items.map((item) => (item === 'separator' ? '---' : item.label));
}

function item(
  items: (MenuItem | 'separator')[],
  label: string
): MenuItem | undefined {
  return items.find(
    (entry): entry is MenuItem => entry !== 'separator' && entry.label === label
  );
}

/** The "Move to" submenu, built as if it had just opened. */
function moveTargets(items: (MenuItem | 'separator')[]): MenuItem[] {
  return item(items, 'Move to')?.buildChildren?.() ?? [];
}

const targetRows = (targets: MenuItem[]) =>
  targets.map((t) => (t.disabled ? [t.label, t.hint] : t.label));

function note(overrides: Partial<NoteSummary> = {}): NoteSummary {
  return {
    id: 'n1',
    parent_collection_id: null,
    title: 'Note',
    position: 0,
    created: '2025-01-01T00:00:00Z',
    modified: '2025-01-01T00:00:00Z',
    tags: [],
    trashed: false,
    favourite: false,
    pushed: false,
    note_kind: 'markdown',
    ...overrides
  };
}

function folder(overrides: Partial<Collection> = {}): Collection {
  return {
    id: 'f1',
    parent_collection_id: null,
    name: 'Folder',
    position: 0,
    created: '2025-01-01T00:00:00Z',
    modified: '2025-01-01T00:00:00Z',
    ...overrides
  };
}

/** A plugin whose file-tree button answers with an openMenu effect. */
function registerTemplatesPlugin() {
  tree.notesById = { n1: note({ note_kind: 'kanban' }) };
  registerPlugin({
    manifestVersion: 2,
    id: 'com.example.templates',
    name: 'Templates',
    version: '1.0.0',
    runtime: 'wasm',
    entry: 'plugin.wasm',
    permissions: ['notes.create'],
    contributes: {
      toolbar: [
        {
          id: 'new-from-template',
          location: 'file-tree',
          labelKey: 'toolbar.newFromTemplate',
          icon: 'icons/templates.svg',
          action: { type: 'script', export: 'newFromTemplate' }
        }
      ],
      i18n: {
        en: {
          'toolbar.newFromTemplate': 'New from template'
        }
      }
    }
  });
  pluginApi.runScript.mockResolvedValue({
    effect: 'openMenu',
    items: [
      {
        label: 'Daily note',
        run: { effect: 'createNoteFromNote', sourceNoteId: 'n1' }
      }
    ]
  });
}

beforeEach(() => {
  tree.notesById = {};
  tree.collectionsById = {};
  authSession.current = null;
  resetPluginRegistry();
  pluginApi.runScript.mockReset();
});

describe('root menu', () => {
  it('offers the create actions when the source is writable', () => {
    const { menuItemsForTarget } = createMenuBuilder(context());
    return menuItemsForTarget({ kind: 'root' }).then((items) => {
      expect(labels(items)).toContain('New note');
      expect(labels(items)).toContain('New folder');
    });
  });

  it('is empty when the user may not create anything', async () => {
    const { menuItemsForTarget } = createMenuBuilder(
      context({ canCreate: false, canReorganize: false })
    );
    expect(await menuItemsForTarget({ kind: 'root' })).toEqual([]);
  });

  it('offers joining by a link to someone who is signed in', async () => {
    const { menuItemsForTarget } = createMenuBuilder(context());
    expect(labels(await menuItemsForTarget({ kind: 'root' }))).not.toContain(
      'Join shared folder…'
    );

    authSession.current = {
      username: 'alice',
      server_url: 'https://example.invalid'
    };
    const items = await menuItemsForTarget({ kind: 'root' });
    expect(labels(items).slice(-2)).toEqual(['---', 'Join shared folder…']);

    item(items, 'Join shared folder…')?.onSelect?.();
    expect(joinLinkDialog.open).toBe(true);
    closeJoinLinkDialog();
  });

  it('offers joining in the shared view, where nothing can be created', async () => {
    authSession.current = {
      username: 'alice',
      server_url: 'https://example.invalid'
    };
    const shared = createMenuBuilder(
      context({ source: 'shared', canCreate: false, canReorganize: false })
    );
    expect(labels(await shared.menuItemsForTarget({ kind: 'root' }))).toEqual([
      'Join shared folder…'
    ]);

    // Nowhere else that is read-only.
    const favourites = createMenuBuilder(
      context({ source: 'favourites', canCreate: false, canReorganize: false })
    );
    expect(await favourites.menuItemsForTarget({ kind: 'root' })).toEqual([]);
  });

  it('renders plugin file-tree openMenu effects as hover submenus', async () => {
    registerTemplatesPlugin();

    const { menuItemsForTarget } = createMenuBuilder(context());
    const items = await menuItemsForTarget({ kind: 'root' });
    const templates = item(items, 'New from template');

    expect(templates?.children?.map((child) => child.label)).toEqual([
      'Daily note'
    ]);
    expect(templates?.pluginIcon).toEqual({
      pluginId: 'com.example.templates',
      file: 'icons/templates.svg'
    });
    expect(templates?.children?.[0]?.noteKind).toBe('kanban');
    expect(templates?.onSelect).toBeUndefined();
    expect(pluginApi.runScript).toHaveBeenCalledWith(
      'com.example.templates',
      'newFromTemplate',
      expect.any(Object)
    );
  });

  it('uses a plugin note kind icon for plugin template entries', async () => {
    registerPlugin({
      manifestVersion: 2,
      id: 'com.example.documents',
      name: 'Documents',
      version: '1.0.0',
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create'],
      contributes: {
        i18n: {
          en: {
            'notes.document': 'Document',
            'templates.document': 'New document'
          }
        },
        noteKinds: [
          {
            id: 'document',
            labelKey: 'notes.document',
            icon: 'icons/document.svg',
            render: { export: 'renderDocument' }
          }
        ],
        noteTemplates: [
          {
            id: 'document',
            labelKey: 'templates.document',
            noteKind: 'plugin.com.example.documents.document',
            titleTemplate: 'Untitled document',
            bodyTemplate: ''
          }
        ]
      }
    });

    const { menuItemsForTarget } = createMenuBuilder(context());
    const items = await menuItemsForTarget({ kind: 'root' });

    expect(item(items, 'New document')?.pluginIcon).toEqual({
      pluginId: 'com.example.documents',
      file: 'icons/document.svg'
    });
  });
});

describe('PDF conversion menu', () => {
  it('offers conversion only for PDFs with an editable destination', async () => {
    tree.notesById = { n1: note({ note_kind: 'pdf' }) };
    const target = { kind: 'note', id: 'n1' } as const;
    expect(
      labels(await createMenuBuilder(context()).menuItemsForTarget(target))
    ).toContain('Convert to handwritten note');
    expect(
      labels(
        await createMenuBuilder(
          context({ source: 'trash' })
        ).menuItemsForTarget(target)
      )
    ).not.toContain('Convert to handwritten note');
    expect(
      labels(
        await createMenuBuilder(
          context({ source: 'shared', sharedItemEditable: () => false })
        ).menuItemsForTarget(target)
      )
    ).not.toContain('Convert to handwritten note');
    tree.notesById = { n1: note({ note_kind: 'ink' }) };
    expect(
      labels(await createMenuBuilder(context()).menuItemsForTarget(target))
    ).not.toContain('Convert to handwritten note');
  });
});

describe('folder create submenu', () => {
  it('offers one entry per enabled note type plus a nested folder', async () => {
    const { folderCreateMenuItems } = createMenuBuilder(context());
    const menuItems = await folderCreateMenuItems('folder-1');
    const items = labels(menuItems);

    expect(items).toContain('New note');
    expect(items).toContain('New folder');
    for (const label of [
      'New note',
      'New drawing canvas',
      'New handwritten note',
      'Import PDF',
      'New Kanban board',
      'New folder'
    ]) {
      expect(
        item(menuItems, label)?.icon,
        `${label} should have an icon`
      ).toBeTruthy();
    }
  });

  it('routes every entry at the folder it was opened on', async () => {
    const drafts: Array<[string, string | null]> = [];
    const { folderCreateMenuItems } = createMenuBuilder(
      context({
        startDraft: (kind, parentId) => drafts.push([kind, parentId]),
        startPdfImport: (parentId) => drafts.push(['pdf', parentId])
      })
    );

    for (const entry of await folderCreateMenuItems('folder-1')) {
      if (entry === 'separator') continue;
      entry.onSelect?.();
    }

    expect(drafts).toEqual([
      ['note', 'folder-1'],
      ['drawing', 'folder-1'],
      ['ink', 'folder-1'],
      ['pdf', 'folder-1'],
      ['kanban', 'folder-1'],
      ['folder', 'folder-1']
    ]);
  });
  it('groups the entries under New, keeping a plugin submenu beside it', async () => {
    tree.collectionsById = { f1: folder() };
    registerTemplatesPlugin();
    const drafts: Array<[string, string | null]> = [];
    const { menuItemsForTarget } = createMenuBuilder(
      context({
        groupCreateEntries: true,
        startDraft: (kind, parentId) => drafts.push([kind, parentId])
      })
    );

    const items = await menuItemsForTarget({ kind: 'folder', id: 'f1' });
    expect(labels(items).slice(0, 3)).toEqual([
      'New',
      'New from template',
      '---'
    ]);
    const group = item(items, 'New')!;
    expect(group.children?.map((child) => child.label)).toEqual([
      'New note',
      'New drawing canvas',
      'New handwritten note',
      'Import PDF',
      'New Kanban board',
      'New folder'
    ]);
    group.children?.at(-1)?.onSelect?.();
    expect(drafts).toEqual([['folder', 'f1']]);
    expect(item(items, 'New from template')?.children).toHaveLength(1);
  });
});

describe('batch menu', () => {
  it('is empty for a single item, which uses the per-item menu', async () => {
    const { menuItemsForBatch } = createMenuBuilder(context());
    expect(await menuItemsForBatch([{ kind: 'note', id: 'n1' }])).toEqual([]);
  });

  it('offers restore and delete for a multi-selection in the trash', async () => {
    const { menuItemsForBatch } = createMenuBuilder(
      context({ source: 'trash' })
    );
    const items = labels(
      await menuItemsForBatch([
        { kind: 'note', id: 'n1' },
        { kind: 'note', id: 'n2' }
      ])
    );

    expect(items.some((label) => label.startsWith('Restore'))).toBe(true);
    expect(items.some((label) => label.startsWith('Delete'))).toBe(true);
  });

  it('counts the selection in its labels', async () => {
    const { menuItemsForBatch } = createMenuBuilder(
      context({ source: 'trash' })
    );
    const items = labels(
      await menuItemsForBatch([
        { kind: 'note', id: 'n1' },
        { kind: 'note', id: 'n2' },
        { kind: 'folder', id: 'f1' }
      ])
    );

    expect(items.some((label) => label.includes('3 items'))).toBe(true);
  });

  it('offers move and delete for a home multi-selection when reorganizing is allowed', async () => {
    tree.notesById = { n1: note({ parent_collection_id: 'p' }) };
    tree.collectionsById = { p: folder({ id: 'p' }), f1: folder() };
    const { menuItemsForBatch } = createMenuBuilder(context());

    const items = labels(
      await menuItemsForBatch([
        { kind: 'note', id: 'n1' },
        { kind: 'folder', id: 'f1' }
      ])
    );

    expect(items).toContain('Move to');
    expect(items).toContain('Delete 2 items');
  });

  it('moves a Home item or selection to any folder, and says why not', async () => {
    tree.notesById = {
      n1: note(),
      n2: note({ id: 'n2', parent_collection_id: 'work' })
    };
    tree.collectionsById = {
      work: folder({ id: 'work', name: 'Work' }),
      garden: folder({
        id: 'garden',
        name: 'Garden',
        parent_collection_id: 'work'
      })
    };
    const { menuItemsForBatch, menuItemsForTarget } =
      createMenuBuilder(context());

    const single = moveTargets(
      await menuItemsForTarget({ kind: 'note', id: 'n1' })
    );
    expect(targetRows(single)).toEqual([
      ['Root', 'Already in this folder'],
      'Work',
      'Work / Garden'
    ]);
    single[2].onSelect?.();
    expect(moveNoteTo).toHaveBeenLastCalledWith('n1', 'garden');

    const refs = [
      { kind: 'note' as const, id: 'n2' },
      { kind: 'folder' as const, id: 'garden' }
    ];
    const batch = moveTargets(await menuItemsForBatch(refs));
    expect(targetRows(batch)).toEqual([
      'Root',
      ['Work', 'Already in this folder'],
      [
        'Work / Garden',
        'Cannot move a folder into itself or one of its children.'
      ]
    ]);
    batch[0].onSelect?.();
    expect(moveManyTo).toHaveBeenLastCalledWith(refs, null);
  });

  it('lists the destinations only when the submenu opens', async () => {
    tree.notesById = { n1: note() };
    const items = await createMenuBuilder(context()).menuItemsForTarget({
      kind: 'note',
      id: 'n1'
    });
    tree.collectionsById = { late: folder({ id: 'late', name: 'Late' }) };

    expect(moveTargets(items).map((t) => t.label)).toEqual(['Root', 'Late']);
  });

  it("moves a selection inside an editable share to that share's folders", async () => {
    tree.notesById = {
      n1: note({ id: 'n1', parent_collection_id: 'shared-a' }),
      n2: note({ id: 'n2', parent_collection_id: 'shared-a' })
    };
    tree.collectionsById = {
      'shared-a': folder({
        id: 'shared-a',
        name: 'Book club',
        share_id: 'scope-a',
        shared_role: 'read_write'
      }),
      sub: folder({ id: 'sub', name: 'Sub', parent_collection_id: 'shared-a' }),
      home: folder({ id: 'home', name: 'Home folder' })
    };
    const refs = [
      { kind: 'note' as const, id: 'n1' },
      { kind: 'note' as const, id: 'n2' }
    ];
    const items = await createMenuBuilder(
      context({ source: 'shared' })
    ).menuItemsForBatch(refs);

    expect(labels(items)).toEqual(['Move to', '---', 'Delete 2 items']);
    const targets = moveTargets(items);
    expect(targetRows(targets)).toEqual([
      ['Book club', 'Already in this folder'],
      'Book club / Sub'
    ]);
    targets[1].onSelect?.();
    expect(moveManyTo).toHaveBeenCalledWith(refs, 'sub');
  });

  it('checks the move rules again when a move is chosen', async () => {
    vi.mocked(moveNoteTo).mockClear();
    tree.notesById = { n1: note({ parent_collection_id: 'p' }) };
    tree.collectionsById = {
      p: folder({ id: 'p' }),
      work: folder({ id: 'work', name: 'Work' })
    };
    const items = await createMenuBuilder(context()).menuItemsForTarget({
      kind: 'note',
      id: 'n1'
    });
    const targets = moveTargets(items);
    const moveToRoot = targets.find((t) => t.label === 'Root')!;
    const moveToWork = targets.find((t) => t.label === 'Work')!;
    // While the menu is open, a sync trashes one folder.
    tree.collectionsById = {
      ...tree.collectionsById,
      work: folder({ id: 'work', name: 'Work', trashed: true })
    };
    moveToWork.onSelect?.();
    expect(moveNoteTo).not.toHaveBeenCalled();

    // Then the note's own folder becomes a share from someone else:
    // its notes can no longer leave it for Home.
    tree.collectionsById.p = folder({
      id: 'p',
      share_id: 'scope-a',
      shared_role: 'read_write'
    });

    moveToRoot.onSelect?.();

    expect(moveNoteTo).not.toHaveBeenCalled();
  });

  it('hides shared batch actions across mixed or read-only scopes', async () => {
    tree.notesById = {
      n1: note({ id: 'n1', parent_collection_id: 'shared-a' }),
      n2: note({ id: 'n2', parent_collection_id: 'shared-b' })
    };
    tree.collectionsById = {
      'shared-a': folder({
        id: 'shared-a',
        share_id: 'scope-a',
        shared_role: 'read_write'
      }),
      'shared-b': folder({
        id: 'shared-b',
        share_id: 'scope-b',
        shared_role: 'read_write'
      })
    };
    const { menuItemsForBatch } = createMenuBuilder(
      context({ source: 'shared' })
    );

    expect(
      await menuItemsForBatch([
        { kind: 'note', id: 'n1' },
        { kind: 'note', id: 'n2' }
      ])
    ).toEqual([]);

    tree.notesById.n2.parent_collection_id = 'shared-a';
    tree.collectionsById['shared-a'].shared_role = 'read_only';

    expect(
      await menuItemsForBatch([
        { kind: 'note', id: 'n1' },
        { kind: 'note', id: 'n2' }
      ])
    ).toEqual([]);
  });

  it('offers delete for a uniform editable shared selection', async () => {
    tree.notesById = {
      n1: note({ id: 'n1', parent_collection_id: 'shared-a' }),
      n2: note({ id: 'n2', parent_collection_id: 'shared-a' })
    };
    tree.collectionsById = {
      'shared-a': folder({
        id: 'shared-a',
        share_id: 'scope-a',
        shared_role: 'read_write'
      })
    };
    const { menuItemsForBatch } = createMenuBuilder(
      context({ source: 'shared' })
    );

    expect(
      labels(
        await menuItemsForBatch([
          { kind: 'note', id: 'n1' },
          { kind: 'note', id: 'n2' }
        ])
      )
    ).toEqual(['Move to', '---', 'Delete 2 items']);
  });
});

describe('note menu', () => {
  it('offers normal note actions including split/open commands', async () => {
    tree.notesById = {
      n1: note({ title: 'Draft', parent_collection_id: 'p' })
    };
    tree.collectionsById = { p: folder({ id: 'p' }) };
    const opened: string[] = [];
    const renamed: string[] = [];
    const { menuItemsForTarget } = createMenuBuilder(
      context({
        onOpenNoteRight: (id) => opened.push(`right:${id}`),
        onOpenNoteBelow: (id) => opened.push(`below:${id}`),
        onOpenInNewWindow: (id) => opened.push(`window:${id}`),
        startRename: (_kind, id, current) => renamed.push(`${id}:${current}`)
      })
    );

    const items = await menuItemsForTarget({ kind: 'note', id: 'n1' });

    expect(labels(items)).toEqual([
      'Open',
      'Open to the right',
      'Open below',
      'Open in new window',
      '---',
      'Export',
      '---',
      'Rename…',
      'Move to',
      '---',
      'Delete'
    ]);

    item(items, 'Open to the right')?.onSelect?.();
    item(items, 'Open below')?.onSelect?.();
    item(items, 'Open in new window')?.onSelect?.();
    item(items, 'Rename…')?.onSelect?.();

    expect(opened).toEqual(['right:n1', 'below:n1', 'window:n1']);
    expect(renamed).toEqual(['n1:Draft']);
  });

  it('offers no move in a plugin view, which shows no folders', async () => {
    tree.notesById = { n1: note({ title: 'Draft' }) };
    const { menuItemsForTarget } = createMenuBuilder(
      context({
        source: 'plugin:com.mindstream.journal:calendar',
        canCreate: false,
        canReorganize: false,
        startMove: () => {}
      })
    );

    const items = labels(await menuItemsForTarget({ kind: 'note', id: 'n1' }));

    expect(items).toContain('Rename…');
    expect(items).toContain('Delete');
    expect(items.filter((label) => label.startsWith('Move'))).toEqual([]);
  });

  it('allows exporting read-only shared notes without edit actions', async () => {
    tree.notesById = {
      n1: note({ parent_collection_id: 'shared-root' })
    };
    tree.collectionsById = {
      'shared-root': folder({
        id: 'shared-root',
        share_id: 'scope-a',
        shared_role: 'read_only'
      })
    };
    const { menuItemsForTarget } = createMenuBuilder(
      context({
        source: 'shared',
        sharedItemEditable: () => false,
        startMove: () => {}
      })
    );

    expect(
      labels(await menuItemsForTarget({ kind: 'note', id: 'n1' }))
    ).toEqual(['Open', '---', 'Export']);
  });

  function seedShares() {
    tree.collectionsById = {
      'shared-root': folder({
        id: 'shared-root',
        name: 'Book club',
        share_id: 'scope-a',
        shared_role: 'read_write'
      }),
      sub: folder({
        id: 'sub',
        name: 'Sub',
        parent_collection_id: 'shared-root'
      }),
      deep: folder({ id: 'deep', name: 'Deep', parent_collection_id: 'sub' }),
      other: folder({
        id: 'other',
        name: 'Other',
        parent_collection_id: 'shared-root'
      }),
      home: folder({ id: 'home', name: 'Home folder' }),
      theirs: folder({
        id: 'theirs',
        name: 'Theirs',
        share_id: 'scope-b',
        shared_role: 'read_write'
      })
    };
  }

  it('moves an editable shared note within its share, never to root', async () => {
    tree.notesById = {
      n1: note({ parent_collection_id: 'shared-root' })
    };
    seedShares();
    const { menuItemsForTarget } = createMenuBuilder(
      context({
        source: 'shared',
        sharedItemEditable: () => true
      })
    );

    const items = await menuItemsForTarget({ kind: 'note', id: 'n1' });

    expect(labels(items)).toEqual([
      'Open',
      '---',
      'Export',
      '---',
      'Rename…',
      'Move to',
      'Delete'
    ]);
    const targets = moveTargets(items);
    expect(targetRows(targets)).toEqual([
      ['Book club', 'Already in this folder'],
      'Book club / Other',
      'Book club / Sub',
      'Book club / Sub / Deep'
    ]);
    targets[2].onSelect?.();
    expect(moveNoteTo).toHaveBeenCalledWith('n1', 'sub');
  });

  it('keys same-named share targets apart', async () => {
    tree.notesById = {
      n1: note({ parent_collection_id: 'shared-root' })
    };
    seedShares();
    tree.collectionsById.twin = folder({
      id: 'twin',
      name: 'Sub',
      parent_collection_id: 'shared-root'
    });
    const { menuItemsForTarget } = createMenuBuilder(
      context({ source: 'shared' })
    );

    const items = await menuItemsForTarget({ kind: 'note', id: 'n1' });
    // ContextMenu keys submenu entries by `id ?? label`.
    const keys = moveTargets(items).map((child) => child.id ?? child.label);

    expect(keys).toHaveLength(5);
    expect(new Set(keys).size).toBe(5);
  });

  it('opens the folder picker for a favourite in an editable share', async () => {
    tree.notesById = {
      n1: note({ parent_collection_id: 'sub', favourite: true })
    };
    seedShares();
    const picked: unknown[] = [];
    const { menuItemsForTarget } = createMenuBuilder(
      context({
        source: 'favourites',
        startMove: (target) => picked.push(target)
      })
    );

    const items = await menuItemsForTarget({ kind: 'note', id: 'n1' });

    expect(labels(items)).not.toContain('Move to');
    item(items, 'Move to…')?.onSelect?.();
    expect(picked).toEqual([{ kind: 'note', id: 'n1' }]);
  });
});

describe('folder menu', () => {
  it('adds owner sharing actions for signed-in shared-by-me folders', async () => {
    authSession.current = {
      username: 'alice',
      server_url: 'https://example.invalid'
    };
    tree.collectionsById = {
      f1: folder({ shared_by_me: true })
    };
    const { menuItemsForTarget } = createMenuBuilder(context());

    const items = await menuItemsForTarget({ kind: 'folder', id: 'f1' });
    const sharing = item(items, 'Sharing');

    expect(sharing?.children?.map((child) => child.label)).toEqual([
      'Share folder…',
      'Manage access…',
      'Stop sharing…'
    ]);
    expect(sharing?.icon).toBeTruthy();
    expect(sharing?.children?.every((child) => child.icon)).toBe(true);
  });

  it('sends a folder inside a share to the shared folder', async () => {
    authSession.current = {
      username: 'alice',
      server_url: 'https://example.invalid'
    };
    const shared = (id: string, name: string, parent: string | null) =>
      folder({
        id,
        name,
        parent_collection_id: parent,
        share_id: `space-${id}`,
        space_id: `space-${id}`,
        shared_by_me: true
      });
    tree.collectionsById = {
      work: shared('work', 'Work', null),
      client: folder({
        id: 'client',
        name: 'Client',
        parent_collection_id: 'work',
        space_id: 'space-work'
      }),
      // A share of its own further in is a top too.
      inner: shared('inner', 'Inner', 'client'),
      plain: folder({ id: 'plain', name: 'Plain', space_id: 'vault' })
    };
    const { menuItemsForTarget } = createMenuBuilder(context());
    const sharing = async (id: string) =>
      item(await menuItemsForTarget({ kind: 'folder', id }), 'Sharing')
        ?.children ?? [];

    const entries = await sharing('client');
    expect(targetRows(entries)).toEqual([
      ['Share folder…', 'Part of the shared folder “Work”'],
      'Share “Work”…'
    ]);
    entries[1].onSelect?.();
    expect(shareDialog.collectionId).toBe('work');
    closeCollectionShareDialog();

    expect(targetRows(await sharing('inner'))[0]).toBe('Share folder…');
    expect(targetRows(await sharing('plain'))).toEqual(['Share folder…']);
  });

  it('offers leave and manage actions for editable shared root anchors', async () => {
    tree.collectionsById = {
      f1: folder({ share_id: 'scope-a', shared_role: 'admin' })
    };
    const { menuItemsForTarget } = createMenuBuilder(
      context({
        source: 'shared',
        isSharedAnchor: () => true
      })
    );

    const items = await menuItemsForTarget({ kind: 'folder', id: 'f1' });

    const sharing = item(items, 'Sharing');
    expect(sharing?.icon).toBeTruthy();
    expect(sharing?.children?.every((child) => child.icon)).toBe(true);
    expect(labels(items)).toContain('Leave shared folder…');
    expect(labels(items)).not.toContain('Rename folder…');
    expect(labels(items)).not.toContain('Delete');
  });

  it('moves an editable shared sub-folder within its share', async () => {
    tree.collectionsById = {
      root: folder({
        id: 'root',
        name: 'Book club',
        share_id: 'scope-a',
        shared_role: 'read_write'
      }),
      sub: folder({ id: 'sub', name: 'Sub', parent_collection_id: 'root' }),
      deep: folder({ id: 'deep', name: 'Deep', parent_collection_id: 'sub' }),
      other: folder({
        id: 'other',
        name: 'Other',
        parent_collection_id: 'root'
      }),
      home: folder({ id: 'home', name: 'Home folder' })
    };
    const { menuItemsForTarget } = createMenuBuilder(
      context({ source: 'shared' })
    );

    const items = await menuItemsForTarget({ kind: 'folder', id: 'sub' });
    const targets = moveTargets(items);

    const intoItself =
      'Cannot move a folder into itself or one of its children.';
    expect(targetRows(targets)).toEqual([
      ['Book club', 'Already in this folder'],
      'Book club / Other',
      ['Book club / Sub', intoItself],
      ['Book club / Sub / Deep', intoItself]
    ]);
    targets[1].onSelect?.();
    expect(moveCollectionTo).toHaveBeenCalledWith('sub', 'other');

    const picked: unknown[] = [];
    const mobile = createMenuBuilder(
      context({ source: 'shared', startMove: (target) => picked.push(target) })
    );
    item(
      await mobile.menuItemsForTarget({ kind: 'folder', id: 'sub' }),
      'Move to…'
    )?.onSelect?.();
    expect(picked).toEqual([{ kind: 'folder', id: 'sub' }]);
  });

  it('hides read-only shared sub-folders', async () => {
    tree.collectionsById = {
      root: folder({
        id: 'root',
        share_id: 'scope-a',
        shared_role: 'read_only'
      }),
      child: folder({ id: 'child', parent_collection_id: 'root' })
    };
    const { menuItemsForTarget } = createMenuBuilder(
      context({ source: 'shared' })
    );

    expect(await menuItemsForTarget({ kind: 'folder', id: 'child' })).toEqual(
      []
    );
  });

  it('uses trash folder actions for folders in the trash', async () => {
    tree.collectionsById = {
      binned: folder({ id: 'binned', name: 'Binned', trashed: true }),
      f1: folder({ parent_collection_id: 'binned' })
    };
    const { menuItemsForTarget } = createMenuBuilder(context());

    expect(
      labels(await menuItemsForTarget({ kind: 'folder', id: 'f1' }))
    ).toEqual(['Restore', 'Delete permanently']);
  });

  it('shows empty-trash state from the root trash menu', async () => {
    const { menuItemsForTarget } = createMenuBuilder(
      context({
        source: 'trash',
        trashItemCount: 0,
        emptyTrashPending: true
      })
    );

    const items = await menuItemsForTarget({ kind: 'root' });

    expect(labels(items)).toEqual(['Empty trash (0)']);
    expect(item(items, 'Empty trash (0)')?.disabled).toBe(true);
  });

  it('offers no empty-trash in the shared half of the trash', async () => {
    const { menuItemsForTarget } = createMenuBuilder(
      context({ source: 'trash', trashScope: 'shared', trashItemCount: 2 })
    );

    expect(await menuItemsForTarget({ kind: 'root' })).toEqual([]);
  });
});

describe('batch menu — handler bodies', () => {
  const twoItems = [
    { kind: 'note' as const, id: 'n1' },
    { kind: 'note' as const, id: 'n2' }
  ];

  it('runs trash restore/purge handlers (purge gated on confirm)', async () => {
    confirmMock.mockReset().mockResolvedValue(true);
    const { menuItemsForBatch } = createMenuBuilder(
      context({ source: 'trash' })
    );
    const built = await menuItemsForBatch(twoItems);
    for (const entry of built) {
      if (entry !== 'separator' && entry.onSelect) await entry.onSelect();
    }
    expect(confirmMock).toHaveBeenCalled();
  });

  it('does not purge when the confirm is declined', async () => {
    confirmMock.mockReset().mockResolvedValue(false);
    const { menuItemsForBatch } = createMenuBuilder(
      context({ source: 'trash' })
    );
    const built = await menuItemsForBatch(twoItems);
    const del = built.find(
      (e) => e !== 'separator' && e.label.includes('permanently')
    ) as MenuItem;
    await del.onSelect?.();
    expect(confirmMock).toHaveBeenCalled();
  });

  it('returns no batch actions in a read-only / non-reorganizable view', async () => {
    const { menuItemsForBatch } = createMenuBuilder(
      context({ canReorganize: false })
    );
    expect(await menuItemsForBatch(twoItems)).toEqual([]);
  });
});
