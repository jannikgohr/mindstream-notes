/**
 * Building the file-tree context menu.
 *
 * Which entries a right-click offers depends on a lot: what was clicked,
 * how many items are selected, whether the target sits in the trash or
 * inside a shared folder, whether the user may write there, and which
 * note types are enabled. That decision table is this module's whole
 * job — it returns menu *data*, and the commands it wires up are supplied
 * by the explorer through [`MenuBuildContext`].
 */

import type { MenuItem } from './context-menu-types';
import { imageOptions } from '$lib/note-exporters/image-options.svelte';
import { noteTypeEnabled } from '$lib/notes/note-types';
import {
  pluginTemplateEntries,
  pluginTemplateNoteKind
} from '$lib/plugins/menu';
import { pluginNoteKind } from '$lib/plugins/registry.svelte';
import { visiblePluginToolbarButtons } from '$lib/plugins/toolbar-visibility.svelte';
import { resolvePluginString } from '$lib/plugins/plugin-i18n';
import {
  menuItemFromPluginEffect,
  pluginButtonEffect
} from '$lib/plugins/effects';
import { confirm } from './confirm-dialog.svelte';
import {
  tree,
  moveManyTo,
  moveCollectionTo,
  moveNoteTo,
  restoreMany as restoreManyItems,
  restoreCollection,
  restoreNote
} from '$lib/stores/tree.svelte';
import { getSettingValue } from '$lib/settings/store.svelte';
import { convertMarkdown, purgeItems } from './file-tree-actions';
import { trashWithUndo } from './trash-with-undo';
import { toastRefusal } from '$lib/account/refusal';
import { pushToast } from './toast.svelte';
import {
  itemsMoveRefusal,
  moveRefusal,
  moveRefusalMessage
} from '$lib/stores/move-rules';
import {
  destinationRefusalMessage,
  moveDestinations
} from '$lib/stores/move-destinations';
import { authSession } from '$lib/api/auth.svelte';
import { tUi, tUiFormat, tUiCount } from '$lib/settings/i18n.svelte';
import {
  collectionIsSharedByMe,
  collectionUserCanManageSharing,
  collectionIsUnderTrash,
  noteIsUnderShared,
  shareAround,
  sharedBatchIsEditable,
  sharedFolderIsEditable,
  trashItemWritable,
  type TrashScope
} from '$lib/stores/note-source.svelte';
import { openCollectionShareDialog } from './share-dialog.svelte';
import { openJoinLinkDialog } from './join-link-dialog.svelte';
import type {
  DraftKind,
  MenuTarget,
  TreeItemRef
} from './file-explorer-helpers';
import type { DesktopNoteSource } from '$lib/stores/note-source.svelte';
import { noteKindIcon } from './note-kind-icon';
import {
  Download,
  ExternalLink,
  FolderInput,
  FolderPlus,
  Link,
  Pencil,
  Plus,
  RotateCcw,
  Share2,
  Trash2,
  Unlink,
  UserRoundCog
} from '@lucide/svelte';
import { shortName } from '$lib/utils';

/**
 * The explorer state and commands the menu builder reads.
 *
 * Values are getters over the component's `$state`; the functions are the
 * explorer's own actions, so choosing an entry runs the same code path the
 * toolbar and keyboard shortcuts do. The mobile note list builds its menus
 * here too: it leaves out the create and open commands, which it offers
 * elsewhere, and passes `startMove` for its folder picker.
 */
export interface MenuBuildContext extends Partial<CreateCommands> {
  readonly source: DesktopNoteSource;
  readonly canCreate: boolean;
  readonly canReorganize: boolean;
  readonly emptyTrashPending: boolean;
  readonly trashItemCount: number;
  readonly trashScope: TrashScope;
  /** Put a folder's create entries in one "New" submenu, for short menus. */
  readonly groupCreateEntries?: boolean;
  isSharedAnchor(folderId: string): boolean;
  sharedItemEditable(item: TreeItemRef): boolean;
  convertPdfNote(id: string): Promise<void>;
  startRename(kind: 'note' | 'folder', id: string, current: string): void;
  /** Open the folder picker for the item. Without it, "Move to" is a
   * submenu of the same destinations. */
  startMove?(item: TreeItemRef): void;
  startEmptyTrash(): Promise<void>;
  leaveShared(id: string): Promise<void>;
  stopSharing(id: string): Promise<void>;
  runNoteExporter(
    ...args: Parameters<RunNoteExporter>
  ): ReturnType<RunNoteExporter>;
  /** Opening a note — the explorer's own props, forwarded. */
  readonly onOpenNote?: (id: string) => void;
  readonly onOpenNoteRight?: (id: string) => void;
  readonly onOpenNoteBelow?: (id: string) => void;
  readonly onOpenInNewWindow?: (id: string) => void;
}

interface CreateCommands {
  startDraft(kind: DraftKind, parentId: string | null): void;
  /** Start a name-first inline draft that creates a note from a plugin template. */
  startPluginTemplateDraft(
    pluginId: string,
    templateId: string,
    parentId: string | null
  ): void;
  startPdfImport(parentId: string | null): void;
}

/** Drop leading, trailing and doubled separators. */
export function tidySeparators(
  items: (MenuItem | 'separator')[]
): (MenuItem | 'separator')[] {
  const out: (MenuItem | 'separator')[] = [];
  for (const item of items) {
    if (
      item === 'separator' &&
      (out.length === 0 || out.at(-1) === 'separator')
    )
      continue;
    out.push(item);
  }
  if (out.at(-1) === 'separator') out.pop();
  return out;
}

type RunNoteExporter = (
  id: string,
  label: string,
  run: () => Promise<void>
) => Promise<void>;

/**
 * The plugin create group for a surface. Every entry here is defined entirely by
 * a plugin — the app supplies none of its text:
 *   - each enabled plugin note-kind template becomes its own "New …" entry
 *     labelled by the template's `labelKey` (e.g. a Typst document), opening a
 *     name-first draft;
 *   - each enabled plugin's declared `file-tree` toolbar action becomes an entry
 *     labelled by the button's `labelKey` (e.g. the Templates plugin's "New from
 *     template"); the host asks the plugin for its effect while building the
 *     menu, so returned `openMenu` effects can render as hover submenus.
 * Returns `[]` when no plugin contributes either, so the caller fences it with
 * separators only when it's non-empty. Shared by the root and folder create
 * menus, inheriting their write / shared read-only gating.
 */
async function pluginCreateMenuItems(
  create: CreateCommands,
  parentId: string | null
): Promise<MenuItem[]> {
  // Plugin note kinds (e.g. a Typst document) open a name-first inline draft
  // like "New note" does, so the file name can be set before the note exists.
  const items: MenuItem[] = pluginTemplateEntries().map((entry) => {
    const noteKind = pluginTemplateNoteKind(entry.pluginId, entry.templateId);
    const pluginKind = pluginNoteKind(noteKind);
    return {
      id: `plugin-template:${entry.pluginId}:${entry.templateId}`,
      label: entry.label,
      noteKind: noteKind ?? undefined,
      pluginIcon: pluginKind?.contribution?.icon
        ? {
            pluginId: pluginKind.pluginId,
            file: pluginKind.contribution.icon
          }
        : undefined,
      onSelect: () =>
        create.startPluginTemplateDraft(
          entry.pluginId,
          entry.templateId,
          parentId
        )
    };
  });

  // Plugin-declared file-tree actions (e.g. the Templates plugin's "New from
  // template"). Both the label and the behaviour come from the plugin — the app
  // adds no text: the label is the button's own i18n string and an `openMenu`
  // effect becomes a native hover submenu.
  for (const { pluginId, button } of visiblePluginToolbarButtons('file-tree')) {
    const effect = await pluginButtonEffect(pluginId, button);
    if (!effect) continue;
    const id = `plugin-filetree:${pluginId}:${button.id}`;
    const item = menuItemFromPluginEffect(
      pluginId,
      id,
      resolvePluginString(pluginId, button.labelKey ?? button.id),
      effect,
      undefined,
      { defaultParentId: parentId }
    );
    if (button.icon) item.pluginIcon = { pluginId, file: button.icon };
    items.push(item);
  }
  return items;
}

function darkImagesOption(): MenuItem {
  return {
    id: 'freeform.dark',
    label: tUi('export.option.darkMode'),
    get checked() {
      return imageOptions.dark;
    },
    onSelect: () => (imageOptions.dark = !imageOptions.dark)
  };
}

export function createMenuBuilder(ctx: MenuBuildContext) {
  function createCommands(): CreateCommands | null {
    const { startDraft, startPluginTemplateDraft, startPdfImport } = ctx;
    return startDraft && startPluginTemplateDraft && startPdfImport
      ? { startDraft, startPluginTemplateDraft, startPdfImport }
      : null;
  }

  /** Moving one item: with the folder picker, or the submenu without one.
   *  Left out in plugin views. */
  function moveItems(item: TreeItemRef): MenuItem[] {
    // A plugin view lists notes from all over the vault, out of their folders.
    if (ctx.source.startsWith('plugin:')) return [];
    const startMove = ctx.startMove;
    if (!startMove) {
      return moveEntries([item], (target) =>
        item.kind === 'note'
          ? moveNoteTo(item.id, target)
          : moveCollectionTo(item.id, target)
      );
    }
    if (itemsMoveRefusal([item], tree.notesById, tree.collectionsById)) {
      return [];
    }
    return [
      {
        label: tUi('fileTree.menu.moveTo'),
        icon: FolderInput,
        onSelect: () => startMove(item)
      }
    ];
  }

  /** A submenu of the destinations the mobile folder picker lists, by path.
   *  Left out where `items` can't move at all (see $lib/stores/move-rules). */
  function moveEntries(
    items: TreeItemRef[],
    move: (target: string | null) => Promise<unknown>
  ): MenuItem[] {
    if (itemsMoveRefusal(items, tree.notesById, tree.collectionsById)) {
      return [];
    }
    // The tree can change while the menu is open, so ask the rules again.
    const moveTo = (target: string | null) => {
      if (target !== null && !tree.isLive(target)) {
        pushToast(tUi('picker.unavailableFolder'), { variant: 'error' });
        return;
      }
      const refusal = moveRefusal(
        items,
        target,
        tree.notesById,
        tree.collectionsById
      );
      if (refusal) {
        pushToast(moveRefusalMessage(refusal), { variant: 'error' });
        return;
      }
      void move(target).catch(toastRefusal);
    };
    return [
      {
        label: tUi('fileTree.menu.moveToFolder'),
        icon: FolderInput,
        buildChildren: () =>
          moveDestinations(items, tree.notesById, tree.collectionsById).map(
            (d): MenuItem => ({
              id: `move-to:${d.id ?? ''}`,
              label: d.id === null ? tUi('metadata.folder.root') : d.path,
              disabled: d.refusal !== null,
              hint: d.refusal
                ? destinationRefusalMessage(d.refusal)
                : undefined,
              onSelect: () => moveTo(d.id)
            })
          )
      }
    ];
  }

  function openNoteItems(id: string): MenuItem[] {
    const entries: [
      Parameters<typeof tUi>[0],
      ((id: string) => void) | undefined
    ][] = [
      ['fileTree.menu.open', ctx.onOpenNote],
      ['fileTree.menu.openRight', ctx.onOpenNoteRight],
      ['fileTree.menu.openBelow', ctx.onOpenNoteBelow],
      ['fileTree.menu.openNewWindow', ctx.onOpenInNewWindow]
    ];
    return entries.flatMap(([key, open]) =>
      open
        ? [{ label: tUi(key), icon: ExternalLink, onSelect: () => open(id) }]
        : []
    );
  }

  /**
   * Owner-side sharing actions, grouped into their own submenu and shown only
   * when signed in (sharing is Tauri + Etebase only). Returns `[]` when signed
   * out so the whole group disappears.
   */
  function sharingMenuGroup(
    id: string,
    folder: (typeof tree.collectionsById)[string] | undefined
  ): (MenuItem | 'separator')[] {
    if (!authSession.current) return [];
    const outer = folder && shareAround(folder, tree.collectionsById);
    const children: MenuItem[] = [
      {
        label: tUi('sharing.menu.shareFolder'),
        icon: Share2,
        disabled: !!outer,
        hint: outer
          ? tUiFormat('sharing.menu.insideShare', {
              name: shortName(outer.name)
            })
          : undefined,
        onSelect: () => openCollectionShareDialog(id, 'invite')
      }
    ];
    if (outer) {
      children.push({
        label: tUiFormat('sharing.menu.shareOuter', {
          name: shortName(outer.name)
        }),
        icon: Share2,
        onSelect: () => openCollectionShareDialog(outer.id, 'invite')
      });
    }
    if (folder && collectionIsSharedByMe(folder)) {
      children.push(
        {
          label: tUi('sharing.menu.manageAccess'),
          icon: UserRoundCog,
          onSelect: () => openCollectionShareDialog(id, 'access')
        },
        {
          label: tUi('sharing.menu.stopSharing'),
          icon: Unlink,
          destructive: true,
          onSelect: () => void ctx.stopSharing(id)
        }
      );
    }
    return [{ label: tUi('sharing.menu.group'), icon: Share2, children }];
  }

  async function menuItemsForBatch(
    items: TreeItemRef[]
  ): Promise<(MenuItem | 'separator')[]> {
    if (items.length <= 1) return [];
    // A batch is two or more items, so the bundle's plural wording always fits.
    const count = { count: items.length };

    if (ctx.source === 'trash') {
      const writable = items.every((item) =>
        trashItemWritable(item, tree.notesById, tree.collectionsById)
      );
      if (!writable) return [];
      return [
        {
          label: tUiFormat('fileTree.menu.batch.restore', count),
          icon: RotateCcw,
          onSelect: () => void restoreManyItems(items)
        },
        {
          label: tUiFormat('fileTree.menu.batch.deletePermanently', count),
          icon: Trash2,
          destructive: true,
          onSelect: async () => {
            if (
              await confirm({
                title: tUi('fileTree.confirm.purge.title'),
                message: tUiCount('fileTree.confirm.purge.batch', items.length),
                confirmLabel: tUi('fileTree.menu.delete'),
                destructive: true
              })
            ) {
              void purgeItems(items);
            }
          }
        }
      ];
    }

    const deleteBatchLabel = tUiFormat('fileTree.menu.batch.delete', count);
    const deleteBatchItem: MenuItem = {
      label: deleteBatchLabel,
      icon: Trash2,
      shortcut: 'Del',
      destructive: true,
      onSelect: () => void trashWithUndo(items)
    };

    const move = moveEntries(items, (target) => moveManyTo(items, target));
    const withMove = (): (MenuItem | 'separator')[] =>
      move.length > 0
        ? [...move, 'separator', deleteBatchItem]
        : [deleteBatchItem];

    // Shared view: only offer a batch action when every selected item lives in
    // one editable shared scope.
    if (ctx.source === 'shared') {
      if (!sharedBatchIsEditable(items, tree.notesById, tree.collectionsById)) {
        return [];
      }
      return withMove();
    }

    if (!ctx.canReorganize) return [];
    return withMove();
  }

  function builtInNoteCreateMenuItems(
    create: CreateCommands,
    parentId: string | null,
    kanbanLabelKey: 'nav.create.kanban' | 'nav.create.kanbanInFolder'
  ): MenuItem[] {
    return [
      {
        label: tUi('fileTree.newNote'),
        icon: noteKindIcon('markdown'),
        onSelect: () => create.startDraft('note', parentId)
      },
      ...(noteTypeEnabled('freeform')
        ? [
            {
              label: tUi('fileTree.newDrawing'),
              icon: noteKindIcon('freeform'),
              onSelect: () => create.startDraft('drawing', parentId)
            }
          ]
        : []),
      ...(noteTypeEnabled('ink')
        ? [
            {
              label: tUi('fileTree.newInk'),
              icon: noteKindIcon('ink'),
              onSelect: () => create.startDraft('ink', parentId)
            }
          ]
        : []),
      ...(noteTypeEnabled('pdf')
        ? [
            {
              label: tUi('fileTree.importPdf'),
              icon: noteKindIcon('pdf'),
              onSelect: () => create.startPdfImport(parentId)
            }
          ]
        : []),
      ...(noteTypeEnabled('kanban')
        ? [
            {
              label: tUi(kanbanLabelKey),
              icon: noteKindIcon('kanban'),
              onSelect: () => create.startDraft('kanban', parentId)
            }
          ]
        : [])
    ];
  }

  // The "create a … inside this folder" entries, shared between the Home folder
  // menu and the editable-shared folder menu so the two stay in lockstep. The
  // plugin create group is fenced by separators into its own section.
  async function folderCreateMenuItems(
    id: string
  ): Promise<(MenuItem | 'separator')[]> {
    const create = createCommands();
    if (!create) return [];
    const pluginItems = await pluginCreateMenuItems(create, id);
    return [
      ...builtInNoteCreateMenuItems(create, id, 'nav.create.kanbanInFolder'),
      ...(pluginItems.length > 0
        ? (['separator', ...pluginItems, 'separator'] as (
            | MenuItem
            | 'separator'
          )[])
        : []),
      {
        label: tUi('fileTree.newFolder'),
        icon: FolderPlus,
        onSelect: () => create.startDraft('folder', id)
      }
    ];
  }

  /**
   * A folder menu's create section: flat, or one "New" submenu when grouped.
   * ContextMenu nests one level only, so entries with their own submenu (a
   * plugin's openMenu effect) stay beside the group.
   */
  async function folderCreateSection(
    id: string
  ): Promise<(MenuItem | 'separator')[]> {
    const items = await folderCreateMenuItems(id);
    if (!ctx.groupCreateEntries) return items;
    const entries = items.filter((item) => item !== 'separator');
    const leaves = entries.filter((item) => !item.children?.length);
    const nested = entries.filter((item) => item.children?.length);
    return [
      ...(leaves.length > 0
        ? [{ label: tUi('fileTree.menu.new'), icon: Plus, children: leaves }]
        : []),
      ...nested
    ];
  }

  async function menuItemsForTarget(
    target: MenuTarget
  ): Promise<(MenuItem | 'separator')[]> {
    return tidySeparators(await targetMenuItems(target));
  }

  async function targetMenuItems(
    target: MenuTarget
  ): Promise<(MenuItem | 'separator')[]> {
    if (target.kind === 'note') {
      const id = target.id;
      const note = tree.notesById[id];

      // Notes inside the trash get a stripped-down menu.
      if (ctx.source === 'trash' || (note && !tree.isLive(id))) {
        const onOpenNote = ctx.onOpenNote;
        const open: MenuItem[] = onOpenNote
          ? [
              {
                label: tUi('fileTree.menu.open'),
                icon: ExternalLink,
                onSelect: () => onOpenNote(id)
              }
            ]
          : [];
        if (!trashItemWritable(target, tree.notesById, tree.collectionsById))
          return open;
        return [
          ...open,
          'separator',
          {
            label: tUi('fileTree.menu.restore'),
            icon: RotateCcw,
            onSelect: () => void restoreNote(id)
          },
          {
            label: tUi('fileTree.menu.deletePermanently'),
            icon: Trash2,
            destructive: true,
            onSelect: async () => {
              if (
                await confirm({
                  title: tUi('fileTree.confirm.purge.title'),
                  message: tUiFormat('fileTree.confirm.purge.note', {
                    name: shortName(
                      note?.title ?? tUi('fileTree.fallback.note')
                    )
                  }),
                  confirmLabel: tUi('fileTree.menu.delete'),
                  destructive: true
                })
              ) {
                void purgeItems([target]);
              }
            }
          }
        ];
      }

      const items: (MenuItem | 'separator')[] = openNoteItems(id);
      const exporters = note
        ? (await import('$lib/note-exporters')).exportersForNote(note)
        : [];
      if (
        note?.note_kind === 'pdf' &&
        noteTypeEnabled('ink') &&
        (!(
          ctx.source === 'shared' ||
          noteIsUnderShared(note, tree.collectionsById)
        ) ||
          ctx.sharedItemEditable({ kind: 'note', id }))
      ) {
        items.push('separator', {
          id: 'pdf.convert-to-ink',
          label: tUi('ink.pdf.convert'),
          noteKind: 'ink',
          onSelect: () => void ctx.convertPdfNote(id)
        });
      }
      // Into Folio while the vault turns it on, and back out at any time.
      if (
        note?.note_kind === 'markdown' &&
        !note.newer_version &&
        (note.folio || getSettingValue('editor.folio') === true) &&
        (!(
          ctx.source === 'shared' ||
          noteIsUnderShared(note, tree.collectionsById)
        ) ||
          ctx.sharedItemEditable({ kind: 'note', id }))
      ) {
        const toFolio = !note.folio;
        items.push('separator', {
          id: toFolio
            ? 'markdown.convert-to-folio'
            : 'markdown.convert-to-classic',
          label: tUi(
            toFolio
              ? 'fileTree.menu.convertToFolio'
              : 'fileTree.menu.convertToClassic'
          ),
          onSelect: () => void convertMarkdown(note, toFolio)
        });
      }
      if (exporters.length > 0) {
        items.push('separator', {
          label: tUi('fileTree.menu.export'),
          icon: Download,
          children: [
            ...exporters.map((exporter) => ({
              id: exporter.id,
              label: exporter.label,
              onSelect: () =>
                void ctx.runNoteExporter(id, exporter.label, () =>
                  exporter.run(id)
                )
            })),
            ...(note?.note_kind === 'freeform' ? [darkImagesOption()] : [])
          ]
        });
      }
      if (
        ctx.source === 'shared' ||
        (note && noteIsUnderShared(note, tree.collectionsById))
      ) {
        // Inside an editable shared scope, recipients can rename, move within
        // the share and delete the note. Read-only scopes keep the open-only
        // menu built above.
        if (note && ctx.sharedItemEditable({ kind: 'note', id })) {
          items.push(
            'separator',
            {
              label: tUi('fileTree.menu.rename'),
              icon: Pencil,
              shortcut: 'F2',
              onSelect: () =>
                ctx.startRename(
                  'note',
                  id,
                  note?.title ?? tUi('fileTree.fallback.noteTitle')
                )
            },
            ...moveItems({ kind: 'note', id }),
            {
              label: tUi('fileTree.menu.delete'),
              icon: Trash2,
              shortcut: 'Del',
              destructive: true,
              onSelect: () => void trashWithUndo([{ kind: 'note', id }])
            }
          );
        }
        return items;
      }
      items.push(
        'separator',
        {
          label: tUi('fileTree.menu.rename'),
          icon: Pencil,
          shortcut: 'F2',
          onSelect: () =>
            ctx.startRename(
              'note',
              id,
              note?.title ?? tUi('fileTree.fallback.noteTitle')
            )
        },
        ...moveItems({ kind: 'note', id }),
        'separator',
        {
          label: tUi('fileTree.menu.delete'),
          icon: Trash2,
          shortcut: 'Del',
          destructive: true,
          onSelect: () => void trashWithUndo([{ kind: 'note', id }])
        }
      );
      return items;
    }

    if (target.kind === 'folder') {
      const id = target.id;
      const folder = tree.collectionsById[id];

      // Sub-folders inside trash — restore or purge.
      if (
        ctx.source === 'trash' ||
        collectionIsUnderTrash(id, tree.collectionsById)
      ) {
        if (!trashItemWritable(target, tree.notesById, tree.collectionsById))
          return [];
        return [
          {
            label: tUi('fileTree.menu.restore'),
            icon: RotateCcw,
            onSelect: () => void restoreCollection(id)
          },
          {
            label: tUi('fileTree.menu.deletePermanently'),
            icon: Trash2,
            destructive: true,
            onSelect: async () => {
              if (
                await confirm({
                  title: tUi('fileTree.confirm.purge.folderTitle'),
                  message: tUiFormat('fileTree.confirm.purge.folder', {
                    name: shortName(
                      folder?.name ?? tUi('fileTree.fallback.folder')
                    )
                  }),
                  confirmLabel: tUi('fileTree.menu.delete'),
                  destructive: true
                })
              ) {
                void purgeItems([target]);
              }
            }
          }
        ];
      }

      // Shared view: an editable scope lets recipients create inside the folder
      // and (for non-anchor sub-folders) rename/move/delete it. The shared root anchor
      // itself is structurally read-only — create-inside only, no rename/delete/
      // move/share — but always offers "Leave shared folder" (works at any access
      // level, so a view-only root that would otherwise have no menu still can be
      // left). Read-only sub-folders get no menu.
      if (ctx.source === 'shared') {
        const editable = sharedFolderIsEditable(id, tree.collectionsById);
        if (ctx.isSharedAnchor(id)) {
          const canManageShare = folder
            ? collectionUserCanManageSharing(folder)
            : false;
          const items: (MenuItem | 'separator')[] = editable
            ? [...(await folderCreateSection(id)), 'separator']
            : [];
          if (canManageShare) {
            items.push({
              label: tUi('sharing.menu.group'),
              icon: Share2,
              children: [
                {
                  label: tUi('sharing.menu.shareFolder'),
                  icon: Share2,
                  onSelect: () => openCollectionShareDialog(id, 'invite')
                },
                {
                  label: tUi('sharing.menu.manageAccess'),
                  icon: UserRoundCog,
                  onSelect: () => openCollectionShareDialog(id, 'access')
                }
              ]
            });
            items.push('separator');
          }
          items.push({
            label: tUi('sharing.menu.leaveFolder'),
            icon: Share2,
            destructive: true,
            onSelect: () => void ctx.leaveShared(id)
          });
          return items;
        }
        if (!editable) return [];
        return [
          ...(await folderCreateSection(id)),
          'separator',
          {
            label: tUi('fileTree.menu.renameFolder'),
            icon: Pencil,
            shortcut: 'F2',
            onSelect: () =>
              ctx.startRename(
                'folder',
                id,
                folder?.name ?? tUi('fileTree.fallback.folderName')
              )
          },
          ...moveItems({ kind: 'folder', id }),
          {
            label: tUi('fileTree.menu.delete'),
            icon: Trash2,
            shortcut: 'Del',
            destructive: true,
            onSelect: () => void trashWithUndo([{ kind: 'folder', id }])
          }
        ];
      }

      if (!ctx.canCreate) return [];

      return [
        ...(await folderCreateSection(id)),
        'separator',
        {
          label: tUi('fileTree.menu.renameFolder'),
          icon: Pencil,
          shortcut: 'F2',
          onSelect: () =>
            ctx.startRename(
              'folder',
              id,
              folder?.name ?? tUi('fileTree.fallback.folderName')
            )
        },
        ...moveItems({ kind: 'folder', id }),
        ...sharingMenuGroup(id, folder),
        'separator',
        {
          label: tUi('fileTree.menu.delete'),
          icon: Trash2,
          shortcut: 'Del',
          destructive: true,
          onSelect: () => void trashWithUndo([{ kind: 'folder', id }])
        }
      ];
    }

    if (ctx.source === 'trash') {
      if (ctx.trashScope === 'shared') return [];
      return [
        {
          label: tUiFormat('fileTree.menu.emptyTrash', {
            count: ctx.trashItemCount
          }),
          icon: Trash2,
          destructive: true,
          disabled: ctx.trashItemCount === 0 || ctx.emptyTrashPending,
          onSelect: () => void ctx.startEmptyTrash()
        }
      ];
    }

    // Joining needs an account on a server, like the rest of sharing. The
    // shared view offers it although nothing can be created at its root.
    const joinItems: MenuItem[] = authSession.current
      ? [
          {
            label: tUi('sharing.menu.joinByLink'),
            icon: Link,
            onSelect: () => openJoinLinkDialog()
          }
        ]
      : [];

    if (!ctx.canCreate) return ctx.source === 'shared' ? joinItems : [];

    const create = createCommands();
    if (!create) return joinItems;
    const pluginItems = await pluginCreateMenuItems(create, null);
    return [
      ...builtInNoteCreateMenuItems(create, null, 'nav.create.kanban'),
      ...(pluginItems.length > 0
        ? (['separator', ...pluginItems, 'separator'] as (
            | MenuItem
            | 'separator'
          )[])
        : []),
      {
        label: tUi('fileTree.newFolder'),
        icon: FolderPlus,
        onSelect: () => create.startDraft('folder', null)
      },
      ...(joinItems.length > 0
        ? (['separator', ...joinItems] as (MenuItem | 'separator')[])
        : [])
    ];
  }

  return { menuItemsForTarget, menuItemsForBatch, folderCreateMenuItems };
}
