/**
 * User-authored templates: ordinary notes the user designates as templates,
 * with none of the app's premade ones required.
 *
 * Two opt-in sources, both configured by the **Templates plugin**
 * (Settings → Plugins → Templates → Template sources), using the reusable
 * `folder` and `tag` setting primitives:
 *   - a **folder** (`source-folder`, a folder id): every note inside that
 *     folder (at any depth) is a template;
 *   - a **tag** (`source-tag`): every note carrying that tag is a template.
 *
 * Templates are **note-kind agnostic**: the source can be a markdown note, a
 * kanban board, or a plugin-owned kind (e.g. a Typst document), and creating
 * from it produces a note of that *same* kind — so a Typst template makes a
 * Typst note. Trashed notes are excluded, and notes whose kind belongs to a
 * plugin that is turned off, since nothing could open the copy.
 *
 * The folder setting clears when its folder is deleted; the tag setting stays
 * (settings/pickers.svelte.ts). Creating a note from a user template
 * copies the source note's tags (minus the template tag) and its title and
 * body with `{{…}}` placeholders
 * (`{{date}}`, `{{uuid}}`, `{{date+7d:YYYY-MM-DD}}`, …) interpolated by the
 * **Templates plugin's component** (`renderTemplate`) — the plugin owns the macro
 * engine; the app only performs the note write. The web build runs the same
 * component in the page (`plugins/browser-runtime.ts`).
 *
 * The content of a board, a drawing, a handwritten note or a PDF is its editor
 * document, not its body. The backend copies that as it is, without filling in
 * placeholders (`notes::create_from`).
 */

import { loadNote } from '$lib/api/notes';
import type { NoteKind } from '$lib/api';
import { cursorToNewNote } from '$lib/editor/new-note-focus';
import { flushPendingEditorSaves } from '$lib/editor/suspend-flush';
import { runPluginScript } from '$lib/plugins/run-script';
import { createNoteIn, tree } from '$lib/stores/tree.svelte';
import { tagsForNewNote } from '$lib/stores/tag-filter.svelte';
import { requestOpenNote } from '$lib/stores/open-note-intent.svelte';
import { getSettingValue } from '$lib/settings/store.svelte';
import { i18n, tUi } from '$lib/settings/i18n.svelte';
import { shouldOpenOnCreate } from '$lib/plugins/templates';
import { noteKindIsAvailable, pluginById } from '$lib/plugins/registry.svelte';

/** The Templates plugin owns the source-folder / source-tag settings. */
export const TEMPLATES_PLUGIN_ID = 'com.mindstream.templates.core';
const SOURCE_FOLDER_KEY = `plugins.${TEMPLATES_PLUGIN_ID}.source-folder`;
const SOURCE_TAG_KEY = `plugins.${TEMPLATES_PLUGIN_ID}.source-tag`;

/** A create-menu entry for one user template (a note acting as a template). */
export interface UserTemplateEntry {
  noteId: string;
  label: string;
  /** The source note's kind — the created note inherits it (markdown, kanban, or a plugin kind). */
  noteKind: string;
  /** Which rule surfaced it (a note can match both; tag wins for labelling). */
  source: 'folder' | 'tag';
}

function trimmedSetting(key: string): string {
  const value = getSettingValue(key);
  return typeof value === 'string' ? value.trim() : '';
}

/**
 * True when `collectionId` is `folderId` or has it as an ancestor. Walks the
 * parent chain via the tree's collection map, guarding against cycles.
 */
function isInFolder(collectionId: string | null, folderId: string): boolean {
  const seen = new Set<string>();
  let current = collectionId;
  while (current && !seen.has(current)) {
    if (current === folderId) return true;
    seen.add(current);
    const folder = tree.collectionsById[current];
    if (!folder) return false;
    current = folder.parent_collection_id;
  }
  return false;
}

/**
 * Every note that qualifies as a user template under the current settings,
 * sorted by title. Empty when neither source is configured or the Templates
 * plugin is disabled. Reads the reactive tree + settings, so it re-derives when
 * notes, tags, or the settings change.
 */
export function userTemplateEntries(): UserTemplateEntry[] {
  // Rendering runs the plugin, which refuses while it is disabled.
  if (!pluginById(TEMPLATES_PLUGIN_ID)?.enabled) return [];
  const folderId = trimmedSetting(SOURCE_FOLDER_KEY);
  const tag = trimmedSetting(SOURCE_TAG_KEY);
  if (!folderId && !tag) return [];

  const entries: UserTemplateEntry[] = [];
  for (const note of Object.values(tree.notesById)) {
    if (note.trashed) continue;
    let source: 'folder' | 'tag' | null = null;
    if (tag && note.tags.includes(tag)) source = 'tag';
    else if (folderId && isInFolder(note.parent_collection_id, folderId)) {
      source = 'folder';
    }
    if (!source || !noteKindIsAvailable(note.note_kind)) continue;
    entries.push({
      noteId: note.id,
      label: note.title.trim() || tUi('fileTree.fallback.noteTitle'),
      noteKind: note.note_kind,
      source
    });
  }
  entries.sort((a, b) => a.label.localeCompare(b.label));
  return entries;
}

/** True when at least one user template is currently configured + present. */
export function hasUserTemplates(): boolean {
  return userTemplateEntries().length > 0;
}

/**
 * The tags a note made from `templateNoteId` gets: `inherited` plus the
 * template's own tags, minus the configured template tag, so the new note
 * doesn't become a template.
 */
export function templateTags(
  templateNoteId: string,
  inherited: readonly string[] = []
): string[] {
  const marker = trimmedSetting(SOURCE_TAG_KEY);
  const tags = tree.notesById[templateNoteId]?.tags ?? [];
  return [...inherited, ...tags].filter((tag) => tag !== marker);
}

/**
 * Render a user template note's title + body into their final form, without
 * creating anything. The `{{…}}` interpolation is done by the **Templates
 * plugin's component** (`renderTemplate` export) — the plugin owns the macro engine;
 * the app only feeds it the raw note and performs the resulting write. The title
 * is rendered first so the body can reference the final `{{title}}` (handled
 * inside the plugin). `title` replaces the template note's own title.
 *
 * Date placeholders count from `now`. It goes to the plugin as `date` because
 * the host overwrites any `now` the caller sends with the current time.
 */
async function renderUserTemplate(
  templateNoteId: string,
  now: Date,
  title?: string
): Promise<{ title: string; body: string }> {
  await flushPendingEditorSaves().catch((error) => {
    console.error('[templates] an open editor could not save', error);
  });
  const summary = tree.notesById[templateNoteId];
  const rawTitle =
    title ?? summary?.title ?? tUi('fileTree.fallback.noteTitle');
  const full = await loadNote(templateNoteId);

  const rendered = (await runPluginScript(
    TEMPLATES_PLUGIN_ID,
    'renderTemplate',
    {
      title: rawTitle,
      body: full.body ?? '',
      date: now.toISOString(),
      locale: i18n.language
    }
  )) as { title?: unknown; body?: unknown } | null;

  const renderedTitle =
    typeof rendered?.title === 'string' ? rendered.title.trim() : '';
  const body = typeof rendered?.body === 'string' ? rendered.body : '';
  return { title: renderedTitle || rawTitle, body };
}

/**
 * The rendered body of a user template, for inserting into an existing note
 * (the command palette's "Insert into note" action) or filling a daily note.
 * Only the body is returned; `title`, when given, is what `{{title}}` renders.
 */
export async function renderUserTemplateBody(
  templateNoteId: string,
  now: Date = new Date(),
  title?: string
): Promise<string> {
  return (await renderUserTemplate(templateNoteId, now, title)).body;
}

/**
 * Create a new note by copying a source note — its title + body are
 * interpolated (`{{date}}`, `{{title}}`, …) and written via the app's own
 * `createNoteIn`. The created note inherits the **source note's kind** (a Typst
 * template makes a Typst note, a kanban template a kanban board, …), falling
 * back to markdown only if the source has vanished from the tree. The
 * mechanical half of "create from template": the *policy* (which note, whether
 * to open) is the caller's. Backs the `createNoteFromNote` plugin effect and
 * `createNoteFromUserTemplate`. Returns the new note id.
 */
export async function createNoteFromNote(
  sourceNoteId: string,
  parentId: string | null,
  opts: { open?: boolean } = {},
  now: Date = new Date()
): Promise<string> {
  const open = opts.open ?? true;
  const cursorTo = open ? cursorToNewNote() : undefined;
  const { title, body } = await renderUserTemplate(sourceNoteId, now);
  const noteKind = (tree.notesById[sourceNoteId]?.note_kind ??
    'markdown') as NoteKind;
  const id = await createNoteIn(
    parentId,
    title,
    noteKind,
    body,
    templateTags(sourceNoteId, tagsForNewNote()),
    undefined,
    sourceNoteId
  );
  cursorTo?.(id);
  if (open) requestOpenNote(id);
  return id;
}

/**
 * Create a new markdown note from a user template note and open it (honouring
 * the Templates plugin's `open-on-create` setting). Thin policy wrapper over
 * {@link createNoteFromNote}.
 */
export async function createNoteFromUserTemplate(
  templateNoteId: string,
  parentId: string | null,
  now: Date = new Date()
): Promise<string> {
  return createNoteFromNote(
    templateNoteId,
    parentId,
    { open: shouldOpenOnCreate(TEMPLATES_PLUGIN_ID) },
    now
  );
}
