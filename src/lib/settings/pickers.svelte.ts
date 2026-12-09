/**
 * Data + lifecycle for the `folder` and `tag` setting primitives.
 *
 * These pickers are reusable by any setting — core schema or plugin-contributed.
 * Their choices come from the live vault (folders / notes / tags in use). A
 * folder or note value clears when its target is deleted or trashed. A tag
 * value stays: a tag exists only while a note carries it, and the last note
 * losing it for a while must not undo the user's choice.
 */

import { allTagsInUse, tree } from '$lib/stores/tree.svelte';
import { ALL_SETTINGS, getSettingValue, setSettingValue } from './store.svelte';
import { pluginSettingsSections } from '$lib/plugins/registry.svelte';
import { ancestorIsTrash } from '$lib/editor/trash';
import { folderPathLabel } from '$lib/notes/folder-path';
import { noteIsUnderTrash } from '$lib/stores/note-source.svelte';
import type { Setting } from './types';
import { tUi } from '$lib/settings/i18n.svelte';

export interface PickerItem {
  value: string;
  label: string;
  /** Where the item lives, such as "Parent / Child" for a folder. The picker
   *  shortens this before `name`, so same-named items stay distinguishable. */
  parent?: string;
  name?: string;
}

function pathItem(value: string, parent: string, name: string): PickerItem {
  return {
    value,
    label: parent ? `${parent} / ${name}` : name,
    ...(parent ? { parent, name } : {})
  };
}

/** True when the folder `id` is in the trash, itself or through a folder above. */
function isUnderTrash(id: string): boolean {
  return ancestorIsTrash(id, tree.collectionsById);
}

/**
 * Ids of folders a picker may select: they exist and aren't trashed. A folder
 * moved to Trash counts as deleted, so it drops out of the picker and any
 * setting pointing at it is pruned.
 */
function liveFolderIds(): Set<string> {
  return new Set(
    Object.keys(tree.collectionsById).filter((id) => !isUnderTrash(id))
  );
}

/**
 * Every live folder as `{ id, "Parent / Child" }`, sorted by path. The
 * hierarchical label disambiguates same-named folders (which a plain name never
 * could).
 */
export function folderOptions(): PickerItem[] {
  const byId = tree.collectionsById;
  return [...liveFolderIds()]
    .map((id) =>
      pathItem(
        id,
        folderPathLabel(byId[id].parent_collection_id, byId),
        byId[id].name
      )
    )
    .sort((a, b) => a.label.localeCompare(b.label));
}

/** Every note outside the trash as `{ id, "Folder / Title" }`, sorted by label. */
export function noteOptions(): PickerItem[] {
  const byId = tree.collectionsById;
  return Object.values(tree.notesById)
    .filter((note) => !noteIsUnderTrash(note, byId))
    .map((note) => {
      const title = note.title.trim() || tUi('fileTree.fallback.noteTitle');
      const folder = note.parent_collection_id
        ? folderPathLabel(note.parent_collection_id, byId)
        : '';
      return pathItem(note.id, folder, title);
    })
    .sort((a, b) => a.label.localeCompare(b.label));
}

/** Every tag in use, plus the chosen one when no note carries it. */
export function tagOptions(chosen = ''): PickerItem[] {
  const tags = allTagsInUse();
  const all = chosen && !tags.includes(chosen) ? [...tags, chosen] : tags;
  return all.map((tag) => ({ value: tag, label: tag }));
}

/** A setting that uses a picker primitive, with its resolved runtime id. */
interface PickerSetting {
  id: string;
  kind: 'folder' | 'note';
}

/**
 * Every `folder`/`note` setting across the core schema and all enabled
 * plugins, with the fully-qualified id its value is stored under.
 */
function pickerSettings(): PickerSetting[] {
  const out: PickerSetting[] = [];
  for (const setting of ALL_SETTINGS as Setting[]) {
    if (setting.type === 'folder' || setting.type === 'note') {
      out.push({ id: setting.id, kind: setting.type });
    }
  }
  for (const { pluginId, contribution } of pluginSettingsSections()) {
    for (const setting of contribution.settings) {
      if (setting.type === 'folder' || setting.type === 'note') {
        out.push({
          id: `plugins.${pluginId}.${setting.id}`,
          kind: setting.type
        });
      }
    }
  }
  return out;
}

/**
 * Start the app-lifetime watcher that clears any folder or note setting whose
 * target no longer exists or went to the trash.
 * Runs only once the tree has loaded, so it never clears a valid value before
 * the vault is known. A failed load also marks the tree ready, with an empty
 * or stale tree: another browser tab holding the vault, or a storage error.
 * Pruning then would erase every folder and note setting, so it waits for a
 * load that succeeds. Settings do not sync, so a value never names an item that
 * has yet to arrive. Returns a stop handle (unused for the app-wide instance).
 */
export function startPickerSettingPruning(): () => void {
  return $effect.root(() => {
    $effect(() => {
      if (!tree.ready || tree.error) return;
      // Built only for a setting that holds a value: it walks the vault.
      let folders: Set<string> | undefined;
      for (const { id, kind } of pickerSettings()) {
        const value = getSettingValue(id);
        if (typeof value !== 'string' || value === '') continue;
        let orphaned: boolean;
        if (kind === 'folder') {
          orphaned = !(folders ??= liveFolderIds()).has(value);
        } else {
          const note = tree.notesById[value];
          orphaned = !note || noteIsUnderTrash(note, tree.collectionsById);
        }
        if (orphaned) void setSettingValue(id, '').catch(() => {});
      }
    });
  });
}
