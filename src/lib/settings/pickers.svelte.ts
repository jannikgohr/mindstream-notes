/**
 * Data + lifecycle for the `folder` and `tag` setting primitives.
 *
 * These pickers are reusable by any setting — core schema or plugin-contributed.
 * Their choices come from the live vault (folders / notes / tags in use). A
 * folder or note value clears when its target goes to the trash or is
 * recorded as deleted, not when it is only missing from the tree: a share
 * lost for a while takes its rows with it. A tag value stays: a tag exists
 * only while a note carries it, and the last note losing it for a while must
 * not undo the user's choice.
 */

import { allTagsInUse, tree } from '$lib/stores/tree.svelte';
import { isDeletedNote } from '$lib/stores/deleted-notes.svelte';
import { ALL_SETTINGS, getSettingValue, setSettingValue } from './store.svelte';
import { pluginSettingsSections } from '$lib/plugins/registry.svelte';
import { folderPathLabel } from '$lib/notes/folder-path';
import type { Setting } from './types';
import { tUi, type UiKey } from '$lib/settings/i18n.svelte';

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

/** `items`, plus the chosen id when the tree does not have it right now. */
function withAbsent(
  items: PickerItem[],
  chosen: string,
  known: Record<string, unknown>,
  label: UiKey
): PickerItem[] {
  if (!chosen || chosen in known) return items;
  return [...items, { value: chosen, label: tUi(label) }];
}

/**
 * Every live folder as `{ id, "Parent / Child" }`, sorted by path. The
 * hierarchical label disambiguates same-named folders (which a plain name never
 * could). A chosen folder the tree does not have comes last, as unavailable.
 */
export function folderOptions(chosen = ''): PickerItem[] {
  const byId = tree.collectionsById;
  const live = Object.keys(byId)
    .filter((id) => tree.isLive(id))
    .map((id) =>
      pathItem(
        id,
        folderPathLabel(byId[id].parent_collection_id, byId),
        byId[id].name
      )
    )
    .sort((a, b) => a.label.localeCompare(b.label));
  return withAbsent(live, chosen, byId, 'picker.unavailableFolder');
}

/**
 * Every note outside the trash as `{ id, "Folder / Title" }`, sorted by label.
 * A chosen note the tree does not have comes last, as unavailable.
 */
export function noteOptions(chosen = ''): PickerItem[] {
  const byId = tree.collectionsById;
  const live = Object.values(tree.notesById)
    .filter((note) => tree.isLive(note.id))
    .map((note) => {
      const title = note.title.trim() || tUi('fileTree.fallback.noteTitle');
      const folder = note.parent_collection_id
        ? folderPathLabel(note.parent_collection_id, byId)
        : '';
      return pathItem(note.id, folder, title);
    })
    .sort((a, b) => a.label.localeCompare(b.label));
  return withAbsent(live, chosen, tree.notesById, 'picker.unavailableNote');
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
 * Whether the setting's target went to the trash or, for a note, is recorded
 * as deleted for good. Missing from the tree is neither: a lost share takes
 * its rows away until it comes back. A folder deleted for good elsewhere
 * before this device saw it in the trash has no record and stays chosen.
 */
function removed(id: string, kind: PickerSetting['kind']): boolean {
  const known = kind === 'folder' ? tree.collectionsById : tree.notesById;
  if (id in known) return !tree.isLive(id);
  return kind === 'note' && isDeletedNote(id) === true;
}

/**
 * Start the app-lifetime watcher that clears any folder or note setting whose
 * target went to the trash or was deleted.
 * Runs only once the tree has loaded, so it never clears a valid value before
 * the vault is known. A failed load also marks the tree ready, with an empty
 * or stale tree (another browser tab holding the vault, or a storage error),
 * so it waits for a load that succeeds. Settings do not sync, so a value never
 * names an item that has yet to arrive. Returns a stop handle (unused for the
 * app-wide instance).
 */
export function startPickerSettingPruning(): () => void {
  return $effect.root(() => {
    $effect(() => {
      if (!tree.ready || tree.error) return;
      for (const { id, kind } of pickerSettings()) {
        const value = getSettingValue(id);
        if (typeof value !== 'string' || value === '') continue;
        if (removed(value, kind)) void setSettingValue(id, '').catch(() => {});
      }
    });
  });
}
