/**
 * The host half of the `openOrCreateNote` effect. A plugin answers from a
 * snapshot taken when its call started, so it cannot tell whether a note it
 * asked for a moment ago exists yet. The host looks in its live tree, or for
 * a `match`, in the live plugin data, and runs one lookup and creation at a
 * time per note asked for.
 */

import type { CreateNoteInput, NoteKind } from '$lib/api';
import { noteDataLookup } from '$lib/api/plugin-note-data';
import { collectionIsSharedOrUnderShared } from '$lib/stores/note-source.svelte';
import { requestOpenNote } from '$lib/stores/open-note-intent.svelte';
import {
  createCollectionIn,
  createNoteIn,
  ensureNoteLoaded,
  tree
} from '$lib/stores/tree.svelte';
import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
import { getSettingValue } from '$lib/settings/store.svelte';
import {
  renderUserTemplateBody,
  templateTags,
  TEMPLATES_PLUGIN_ID
} from '$lib/templates/user-templates';
import { resolvePluginString } from './plugin-i18n';
import {
  noteKindIsAvailable,
  pluginById,
  pluginSettingsSections
} from './registry.svelte';

export interface OpenOrCreateRequest {
  /** The plugin asking, whose data `data` and `match` are. */
  pluginId?: string;
  title: string;
  parentId: string | null;
  template?: { sourceNoteId: string; date?: string };
  /** The plugin's data, written with a new note. */
  data?: Record<string, unknown>;
  /** A key of `data` to find the note by, instead of title and folder. */
  match?: string;
  /** Folder names under `parentId` that a new note goes in, made if missing. */
  folders?: string[];
}

const creating = new Map<string, Promise<string>>();
const makingFolders = new Map<string, Promise<string>>();

/**
 * The live folder `name` directly in `parentId`, made if there is none. Not
 * a folder shared with this account, where a note found by its data would
 * not be found again.
 */
async function folderIn(
  parentId: string | null,
  name: string
): Promise<string> {
  const existing = Object.values(tree.collectionsById).find(
    (folder) =>
      folder.parent_collection_id === parentId &&
      folder.name === name &&
      tree.isLive(folder.id) &&
      !collectionIsSharedOrUnderShared(folder.id, tree.collectionsById)
  );
  if (existing) return existing.id;
  // Two daily notes of one new month make its folder once.
  const key = JSON.stringify([parentId, name]);
  let pending = makingFolders.get(key);
  if (!pending) {
    pending = createCollectionIn(parentId, name).finally(() =>
      makingFolders.delete(key)
    );
    makingFolders.set(key, pending);
  }
  return pending;
}

/**
 * Why a note cannot go in `folderId`, naming the plugin's folder setting that
 * holds it. A folder deleted for good on another device leaves no record
 * here, so the setting stays chosen until the user picks another.
 */
function folderUnavailable(pluginId: string | undefined, folderId: string) {
  for (const { pluginId: owner, contribution } of pluginSettingsSections()) {
    if (owner !== pluginId) continue;
    const setting = contribution.settings.find(
      (s) =>
        s.type === 'folder' &&
        getSettingValue(`plugins.${owner}.${s.id}`) === folderId
    );
    if (setting)
      return new Error(
        tUiFormat('plugins.folderSettingUnavailable', {
          setting: resolvePluginString(owner, setting.labelKey),
          section: resolvePluginString(owner, contribution.titleKey)
        })
      );
  }
  return new Error(tUi('plugins.folderUnavailable'));
}

function findNote(parentId: string | null, title: string): string | undefined {
  return Object.values(tree.notesById).find(
    (note) =>
      note.parent_collection_id === parentId &&
      note.title === title &&
      tree.isLive(note.id)
  )?.id;
}

/** `data` as the plugin's entries: key to JSON text. */
function pluginData(
  request: OpenOrCreateRequest
): CreateNoteInput['plugin_data'] {
  if (!request.data || !request.pluginId) return undefined;
  const entries = Object.fromEntries(
    Object.entries(request.data).map(([key, value]) => {
      const json = JSON.stringify(value);
      if (json === undefined)
        throw new Error(`the data for '${key}' is not JSON`);
      return [key, json];
    })
  );
  return { plugin_id: request.pluginId, entries };
}

/** Open the note, creating it first when it doesn't exist. Returns its id. */
export async function openOrCreateNote(
  request: OpenOrCreateRequest
): Promise<string> {
  const data = pluginData(request);
  const { title, parentId, match } = request;
  const marker =
    match !== undefined && data && Object.hasOwn(data.entries, match)
      ? data.entries[match]
      : undefined;
  // The lookup runs under the lock too: a call that starts while another
  // creates the note waits for it rather than finding nothing.
  const find = async () =>
    marker !== undefined
      ? ((await noteDataLookup(data!.plugin_id, match!, marker)) ?? undefined)
      : findNote(parentId, title);
  const key =
    marker !== undefined
      ? JSON.stringify([data!.plugin_id, match, marker])
      : JSON.stringify([parentId, title]);
  const findOrCreate = async () => {
    const found = await find();
    if (found) {
      // The data lookup reads the database, which a sync may have written
      // since the tree last loaded.
      if (marker !== undefined && !(await ensureNoteLoaded(found)))
        throw new Error(tUi('editor.noteLink.unknown'));
      return found;
    }
    // A lookup leaves out folders shared with this account, so a note made
    // there would never be found again, and every request would make another.
    if (
      marker !== undefined &&
      collectionIsSharedOrUnderShared(parentId, tree.collectionsById)
    )
      throw new Error(
        'A note found by its data cannot be created in a folder shared with you'
      );
    if (parentId !== null && !tree.isLive(parentId))
      throw folderUnavailable(request.pluginId, parentId);
    let parent = parentId;
    for (const name of request.folders ?? [])
      parent = await folderIn(parent, name);
    return createNote({ ...request, parentId: parent }, data);
  };
  let pending = creating.get(key);
  if (!pending) {
    pending = findOrCreate().finally(() => creating.delete(key));
    creating.set(key, pending);
  }
  const id = await pending;
  requestOpenNote(id);
  return id;
}

// A named note such as today's journal entry, not one made for the filtered
// view, so it doesn't take the tag filter. It does take its template's tags.
async function createNote(
  { title, parentId, template }: OpenOrCreateRequest,
  data: CreateNoteInput['plugin_data']
): Promise<string> {
  const source = template ? tree.notesById[template.sourceNoteId] : undefined;
  // Templates renders the template; with it disabled the note starts blank,
  // as it does when the plugin that opens the template's kind is off.
  const renders = pluginById(TEMPLATES_PLUGIN_ID)?.enabled === true;
  if (
    !template ||
    !source ||
    !renders ||
    !noteKindIsAvailable(source.note_kind) ||
    !tree.isLive(source.id)
  ) {
    return createNoteIn(parentId, title, 'markdown', undefined, [], data);
  }
  const body = await renderUserTemplateBody(
    source.id,
    templateAnchor(template.date),
    title
  );
  return createNoteIn(
    parentId,
    title,
    source.note_kind as NoteKind,
    body,
    templateTags(source.id),
    data,
    source.id
  );
}

/** `YYYY-MM-DD` at the current time of day, so `{{time}}` still reads as now. */
function templateAnchor(date: string | undefined): Date {
  const now = new Date();
  const match = date ? /^(\d{4})-(\d{2})-(\d{2})$/.exec(date) : null;
  if (!match) return now;
  return new Date(
    Number(match[1]),
    Number(match[2]) - 1,
    Number(match[3]),
    now.getHours(),
    now.getMinutes(),
    now.getSeconds()
  );
}
