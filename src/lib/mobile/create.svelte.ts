/**
 * Creating notes and folders on mobile.
 *
 * The create bar and the item menus both start here, so a note made from a
 * folder's menu goes through the same name sheet and the same store calls as
 * one made from the bar. `MobileLayout` renders the sheet for `mobileCreate`
 * and owns the hidden PDF file input.
 */

import {
  createCollectionIn,
  createNoteIn,
  setNoteFavourite,
  tree
} from '$lib/stores/tree.svelte';
import {
  draftKindToNoteKind,
  type DraftKind
} from '$lib/components/file-explorer-helpers';
import { importPdfs } from '$lib/import-pdfs';
import { nameFailure, toastNameFailure } from '$lib/account/refusal';
import { shareNewFolder } from '$lib/components/new-shared-folder';
import {
  pluginTemplateDefaultTitle,
  pluginTemplateEntries
} from '$lib/plugins/menu';
import { createNoteFromPluginTemplate } from '$lib/plugins/templates';
import { sharedFolderIsEditable } from '$lib/stores/note-source.svelte';
import {
  movePickTarget,
  pickedInto,
  type FolderWays,
  type PickTarget
} from '$lib/stores/gone-folders.svelte';
import type { Collection } from '$lib/api';
import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
import { shortName } from '$lib/utils';
import { mobileState, navigateToEditor, type MobileView } from './state.svelte';

export interface CreatePrompt {
  kind: DraftKind;
  parentId: string | null;
  /** Created in Favourites: mark the note as a favourite. */
  favourite?: boolean;
  /** The Shared tab's new folder: open the Share dialog on it. */
  share?: boolean;
  template?: { pluginId: string; templateId: string };
  /** Pre-filled name, for a template's own default title. */
  initialValue?: string;
  /** The name of the folder it was for, which is gone. */
  gone?: string;
}

export interface CreateOptions {
  favourite?: boolean;
  share?: boolean;
}

/**
 * Where the create bar puts new items, or null where it has none: the open
 * folder in Home or in an editable shared folder, the vault root in
 * Favourites (favourited, so the note lands in the list being looked at).
 * The Shared root has its own actions, and the trash creates nothing.
 */
export function createTargetFor(
  view: MobileView,
  folderId: string | null,
  collectionsById: Record<string, Collection>
): { parentId: string | null; favourite?: boolean } | null {
  if (view === 'home') return { parentId: folderId };
  if (view === 'favourite') return { parentId: null, favourite: true };
  if (
    view === 'shared' &&
    folderId !== null &&
    sharedFolderIsEditable(folderId, collectionsById)
  ) {
    return { parentId: folderId };
  }
  return null;
}

export const mobileCreate = $state<{ prompt: CreatePrompt | null }>({
  prompt: null
});

export function startCreate(
  kind: DraftKind,
  parentId: string | null,
  options: CreateOptions = {}
): void {
  mobileCreate.prompt = { kind, parentId, ...options };
}

/** Name-first creation from a plugin note-kind template, as on desktop. */
export function startTemplateCreate(
  pluginId: string,
  templateId: string,
  parentId: string | null
): void {
  mobileCreate.prompt = {
    kind: 'note',
    parentId,
    template: { pluginId, templateId },
    initialValue: pluginTemplateDefaultTitle(pluginId, templateId)
  };
}

export function cancelCreate(): void {
  mobileCreate.prompt = null;
}

/**
 * Point what is being created at the nearest folder left, see
 * `whenFoldersGo`. Where the view has none, the Shared tab, nothing is
 * created. Returns the folder it was for when that is gone, or null when the
 * name sheet says so itself.
 */
export function leaveGoneTarget(
  view: 'home' | 'shared',
  { nearest, nameOf }: FolderWays
): string | null {
  const { prompt } = mobileCreate;
  let left: string | null = null;
  if (prompt?.parentId) {
    const parentId = nearest(view, prompt.parentId);
    if (parentId !== prompt.parentId) {
      if (parentId || view === 'home') prompt.gone = nameOf(prompt.parentId);
      else {
        left = prompt.parentId;
        mobileCreate.prompt = null;
      }
      prompt.parentId = parentId;
    }
  }
  movePickTarget(pendingPdf, { nearest, nameOf });
  return left;
}

const SHEET_KEYS = {
  note: ['fab.newNote', 'fab.placeholder.noteTitle'],
  drawing: ['fab.newDrawing', 'fab.placeholder.drawingTitle'],
  ink: ['fab.newInk', 'fab.placeholder.inkTitle'],
  kanban: ['fab.newKanban', 'fab.placeholder.kanbanTitle'],
  folder: ['fab.newFolder', 'fab.placeholder.folderName']
} as const;

/** Says that a prompt creates somewhere else than when its sheet opened. */
export function promptNotice(prompt: CreatePrompt): string | undefined {
  if (prompt.gone === undefined) return undefined;
  const folder = prompt.parentId && tree.collectionsById[prompt.parentId];
  return tUiFormat('fab.folderGone', {
    gone: shortName(prompt.gone),
    name: folder ? shortName(folder.name) : tUi('breadcrumb.root.home')
  });
}

/** The name sheet's title and placeholder for a prompt. */
export function promptLabels(prompt: CreatePrompt): {
  title: string;
  placeholder: string;
} {
  if (prompt.template) {
    const { pluginId, templateId } = prompt.template;
    const title =
      pluginTemplateEntries().find(
        (entry) =>
          entry.pluginId === pluginId && entry.templateId === templateId
      )?.label ?? tUi('fab.newNote');
    return { title, placeholder: tUi('fab.placeholder.noteTitle') };
  }
  if (prompt.share) {
    return {
      title: tUi('sharing.newFolder.action'),
      placeholder: tUi('fab.placeholder.folderName')
    };
  }
  const [title, placeholder] = SHEET_KEYS[prompt.kind];
  return { title: tUi(title), placeholder: tUi(placeholder) };
}

/**
 * Create what the prompt asks for. Resolves to the reason when that failed,
 * and the prompt stays then.
 */
export async function commitCreate(name: string): Promise<string | void> {
  const prompt = mobileCreate.prompt;
  const text = name.trim();
  if (!prompt || !text) return;
  const { kind, parentId, template, favourite, share } = prompt;
  const noteKind = draftKindToNoteKind(kind);
  let id: string;
  try {
    if (template) {
      // The renderer opens the note per the plugin's open-on-create setting.
      await createNoteFromPluginTemplate(
        template.pluginId,
        template.templateId,
        parentId,
        {},
        text
      );
      return;
    }
    id = noteKind
      ? await createNoteIn(parentId, text, noteKind)
      : await createCollectionIn(parentId, text);
  } catch (err) {
    console.error('[mobile] create failed', err);
    return nameFailure('fileTree.createFailed', text, err);
  }
  if (mobileCreate.prompt === prompt) mobileCreate.prompt = null;
  if (noteKind) {
    if (favourite) {
      await setNoteFavourite(id, true).catch((err) =>
        toastNameFailure('fileTree.favouriteFailed', text, err)
      );
    }
    navigateToEditor(id);
  } else if (share) shareNewFolder(id, text);
}

// --- PDF import -------------------------------------------------------------

let pdfPicker: HTMLInputElement | null = null;
let pendingPdf: (PickTarget & { favourite: boolean }) | null = null;

/** The layout's hidden file input. Returns the unregister function. */
export function registerPdfPicker(input: HTMLInputElement): () => void {
  pdfPicker = input;
  return () => {
    if (pdfPicker === input) pdfPicker = null;
  };
}

export function startPdfImport(
  parentId: string | null,
  options: Pick<CreateOptions, 'favourite'> = {}
): void {
  if (!pdfPicker) return;
  pendingPdf = {
    view: mobileState.view === 'shared' ? 'shared' : 'home',
    parentId,
    favourite: !!options.favourite
  };
  pdfPicker.value = '';
  pdfPicker.click();
}

export async function importPickedPdf(file: File): Promise<void> {
  const target = pendingPdf;
  pendingPdf = null;
  if (!target) return;
  const parentId = pickedInto(target);
  if (parentId === undefined) return;
  await importPdfs([file], parentId, async (id) => {
    if (target.favourite)
      await setNoteFavourite(id, true).catch((err) =>
        toastNameFailure(
          'fileTree.favouriteFailed',
          tree.notesById[id]?.title ?? file.name,
          err
        )
      );
    navigateToEditor(id);
  });
}
