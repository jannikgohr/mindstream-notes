/**
 * Reactive file tree, hydrated from the Rust API.
 *
 * The store is the only place the rest of the app reads tree data from.
 * A mutation applies the rows its command returns, see `changeTree`; a sync
 * reloads one database snapshot.
 *
 * IDs everywhere: collections and notes both have stable string ids. The
 * older name-based API has been retired; the only place a name is used
 * is the visible label.
 */

import * as api from '$lib/api';
import type {
  Collection,
  CreateNoteInput,
  NoteKind,
  NoteSummary,
  TreeChange,
  TreeItemRef,
  TreeNode
} from '$lib/api';
import { composeTree, type LoadedTree } from '$lib/api/tree';
import { compareLabels } from '$lib/utils';
import { runSync } from '$lib/sync/runner';
import { extractPdfText } from '$lib/pdf/extract-text';
import { toErrorMessage } from '$lib/api/errors';
import { emit, TauriEventName } from '$lib/api/events';
import {
  markVaultReady,
  markVaultUnavailable,
  registerVaultAccessProbe
} from '$lib/storage/vault-access.svelte';
import { ancestorIsTrash } from '$lib/editor/trash';
import { flushPendingEditorSaves } from '$lib/editor/suspend-flush';
import { freeParkedCore } from '$lib/editor/folio/parked-cores';
import { tUi } from '$lib/settings/i18n.svelte';
import { getSettingValue } from '$lib/settings/store.svelte';
import { keepCreatedFolder, tagsForNewNote } from './tag-filter.svelte';

function titleKey(title: string): string {
  return title.trim().toLowerCase();
}

class TreeState {
  // Raw: plain JS objects without deep per-property proxies over every node
  // and summary, which made loading and traversing a large vault slow.
  tree = $state.raw<TreeNode[]>([]);
  #notesById: Record<string, NoteSummary> = {};
  #notesVersion = $state(0);
  #collectionsById: Record<string, Collection> = {};
  #collectionsVersion = $state(0);
  /** Advances when the notes are replaced (a snapshot load, a batch change),
   * never on in-place single-note patches. */
  snapshotVersion = 0;
  /** Advances with every change to what the tree holds, so that `changeTree`
   * sees what happened next to its command. */
  revision = 0;
  /** Advances on modified-only autosaves so views sorted by `modified` or
   * showing timestamps update without copying the map or invalidating
   * alphabetical/created sorts. */
  modifiedVersion = $state(0);
  loading = $state(false);
  /** Why the last load failed. The tree of the load before it stays, and so
   * does this until a load succeeds. */
  error = $state<string | null>(null);
  /** The browser lacks the storage the web app needs, so nothing can load. */
  unsupported = $state(false);
  /** Has loadTree() ever resolved? Used by Layout to gate the dock setup. */
  ready = $state(false);

  get notesById(): Record<string, NoteSummary> {
    void this.#notesVersion;
    return this.#notesById;
  }

  set notesById(value: Record<string, NoteSummary>) {
    this.#notesById = value;
    this.#notesVersion++;
    this.snapshotVersion++;
    this.revision++;
  }

  get collectionsById(): Record<string, Collection> {
    void this.#collectionsVersion;
    return this.#collectionsById;
  }

  set collectionsById(value: Record<string, Collection>) {
    this.#collectionsById = value;
    this.#collectionsVersion++;
    this.revision++;
  }

  /** Patch one note in place in O(1) without copying the map or advancing
   * `snapshotVersion`. Set `modifiedOnly` when only `modified` changed. */
  patchNote(id: string, next: NoteSummary, modifiedOnly = false): void {
    this.#notesById[id] = next;
    if (modifiedOnly) {
      this.modifiedVersion++;
    } else {
      this.#notesVersion++;
    }
    this.revision++;
  }

  /** Patch one collection in place in O(1) without copying the map. */
  patchCollection(id: string, next: Collection): void {
    this.#collectionsById[id] = next;
    this.#collectionsVersion++;
    this.revision++;
  }
  /** Folders in the trash, themselves or through a folder above. */
  #trashedFolders = $derived(
    new Set(
      Object.keys(this.collectionsById).filter((id) =>
        ancestorIsTrash(id, this.collectionsById)
      )
    )
  );

  /** Note ids by title, as {@link titled} compares them. */
  #idsByTitle = $derived.by(() => {
    const ids = new Map<string, string[]>();
    for (const note of Object.values(this.notesById)) {
      const key = titleKey(note.title);
      const same = ids.get(key);
      if (same) same.push(note.id);
      else ids.set(key, [note.id]);
    }
    return ids;
  });

  /** The notes called `title`, whatever its case, those in the trash too. */
  titled(title: string): NoteSummary[] {
    const ids = this.#idsByTitle.get(titleKey(title)) ?? [];
    return ids.map((id) => this.notesById[id]);
  }

  /** Whether the note or folder `id` exists and is out of the trash. */
  isLive(id: string): boolean {
    const note = this.notesById[id];
    if (note) {
      return (
        !note.trashed &&
        !(
          note.parent_collection_id &&
          this.#trashedFolders.has(note.parent_collection_id)
        )
      );
    }
    return id in this.collectionsById && !this.#trashedFolders.has(id);
  }
}

export const tree = new TreeState();

// Coalesces concurrent callers onto a single in-flight fetch. Startup fires
// loadTree() from onMount and again from the dockview bootstrap; without this
// they'd race two fetches whose assignments could interleave.
let inFlight: Promise<void> | null = null;
let pendingReload = false;

/** Reload the tree + summaries from Rust. Idempotent. */
export function loadTree(): Promise<void> {
  if (inFlight) {
    pendingReload = true;
    return inFlight;
  }
  tree.loading = true;
  inFlight = (async () => {
    try {
      do {
        pendingReload = false;
        await doLoadTree();
      } while (pendingReload);
    } finally {
      tree.ready = true;
      tree.loading = false;
      inFlight = null;
    }
  })();
  return inFlight;
}

/**
 * Wait for the load already running, or start one. For callers that need the
 * vault loaded rather than a snapshot newer than their own change: joining
 * keeps a large vault from being read twice at startup.
 */
export function ensureTreeLoaded(): Promise<void> {
  return inFlight ?? loadTree();
}

/**
 * Whether the tree has note `id`, reloading it first when it does not: a sync
 * or another window can make a note the last load has not seen.
 */
export async function ensureNoteLoaded(id: string): Promise<boolean> {
  if (!tree.notesById[id]) await loadTree();
  return id in tree.notesById;
}

/**
 * What a list without entries says while the notes behind it are unknown: the
 * vault is still being read, or could not be. Null once a load worked.
 */
export function notesUnread(): string | null {
  if (tree.error) return `${tUi('fileTree.error')}: ${tree.error}`;
  return tree.ready ? null : tUi('fileTree.loading');
}

async function doLoadTree(): Promise<void> {
  changedElsewhere = false;
  try {
    const result = await api.loadTree();
    if (pendingReload) return;
    show(result);
    tree.error = null;
    tree.unsupported = false;
    // The vault answered with its notes: this window owns it and may write.
    markVaultReady();
  } catch (err) {
    tree.error = toErrorMessage(err);
    tree.unsupported =
      typeof err === 'object' &&
      err !== null &&
      'code' in err &&
      err.code === 'unsupported';
    // Includes a browser tab refused the database lock. Writes stay closed
    // until a load succeeds.
    markVaultUnavailable(tree.error);
    console.error('[tree] loadTree failed', err);
  }
}

function show(loaded: LoadedTree): void {
  tree.tree = loaded.tree;
  tree.notesById = loaded.notesById;
  tree.collectionsById = loaded.collectionsById;
}

// A write that arrives before anything has loaded the vault loads it here.
registerVaultAccessProbe(ensureTreeLoaded);

// ---------- Notes ----------

/**
 * `tags` defaults to the tag filter on screen, so a note created while
 * filtering stays in the view it was created from. Pass `[]` for a note that
 * isn't. `sourceNoteId` is the note `body` was made from.
 */
export async function createNoteIn(
  parentId: string | null,
  title?: string,
  noteKind?: NoteKind,
  body?: string,
  tags: readonly string[] = tagsForNewNote(),
  pluginData?: CreateNoteInput['plugin_data'],
  sourceNoteId?: string
): Promise<string> {
  const note = await changeTree(
    () =>
      api.createNote(
        {
          parent_collection_id: parentId,
          title,
          note_kind: noteKind,
          body,
          tags: normalizeTags([...tags]),
          ...(pluginData ? { plugin_data: pluginData } : {}),
          ...((noteKind ?? 'markdown') === 'markdown' &&
          getSettingValue('editor.folio') === true
            ? { folio: true }
            : {})
        },
        sourceNoteId
      ),
    savedNote
  );
  // Live collab keys live on the etebase server — the per-note crypto_key
  // doesn't exist locally until the first push, and the room id is the
  // etebase Item UID. Kicking off a sync now means the note can join its
  // live room as soon as the round-trip completes; NoteEditor reactively
  // (re-)inits its CollabProvider once tree.notesById[id].pushed is set by
  // the post-push loadTree.
  //
  // Best-effort: silent on offline / not-signed-in failures. If runner
  // coalesced our call with a periodic sync that started just before the
  // create, that earlier sync wouldn't have seen the new dirty row — so
  // we re-run once if the note still hasn't been pushed.
  void (async () => {
    try {
      await runSync();
      if (!tree.notesById[note.id]?.pushed) {
        await runSync();
      }
    } catch (err) {
      console.debug('[tree] post-create sync failed', err);
    }
  })();
  return note.id;
}

/** Make a Markdown note a Folio note (`folio`) or a classic one again. An
 *  open editor's pending save lands first, in the editor it was made in. */
export async function convertMarkdownNote(
  id: string,
  folio: boolean
): Promise<void> {
  await flushPendingEditorSaves();
  await changeTree(() => api.convertNote(id, folio), savedNote);
  freeParkedCore(id);
  void runSync().catch((err: unknown) =>
    console.debug('[tree] post-convert sync failed', err)
  );
}

export async function importPdfIn(
  parentId: string | null,
  file: File,
  tags: readonly string[] = tagsForNewNote()
): Promise<string> {
  const title =
    file.name.replace(/\.pdf$/i, '').trim() ||
    tUi('fileTree.fallback.pdfTitle');
  const note = await changeTree(
    () =>
      api.importPdfNote({
        parent_collection_id: parentId,
        title,
        file,
        tags: normalizeTags([...tags])
      }),
    savedNote
  );
  // Index the PDF's text for cross-note search. Derived/local-only, so it
  // runs off the import path and failures are non-fatal (the background
  // sweep retries un-indexed PDFs later).
  void (async () => {
    try {
      const text = await extractPdfText(
        new Uint8Array(await file.arrayBuffer())
      );
      await api.setPdfText(note.id, text);
    } catch (err) {
      console.debug('[tree] pdf text extraction failed', err);
    }
  })();
  void (async () => {
    try {
      await runSync();
      if (!tree.notesById[note.id]?.pushed) {
        await runSync();
      }
    } catch (err) {
      console.debug('[tree] post-pdf-import sync failed', err);
    }
  })();
  return note.id;
}

export async function renameNote(id: string, title: string): Promise<void> {
  await api.saveNote({ id, title });
  const modified = new Date().toISOString();
  applyNoteChange({ id, title, modified });
  broadcastNoteChange({ id, title, modified });
  if (inFlight) await loadTree();
}

/** Put a note in the trash where it is. */
export async function trashNote(id: string): Promise<void> {
  await trashMany([{ kind: 'note', id }]);
}

/** A move into a trashed folder puts the note in the trash too. */
async function saveEditorsBeforeTrashing(
  targetCollectionId: string | null
): Promise<void> {
  if (!ancestorIsTrash(targetCollectionId, tree.collectionsById)) return;
  await flushPendingEditorSaves();
}

export async function moveNoteTo(
  noteId: string,
  targetCollectionId: string | null
): Promise<void> {
  await saveEditorsBeforeTrashing(targetCollectionId);
  await changeTree(
    () =>
      api.saveNote({ id: noteId, parent_collection_id: targetCollectionId }),
    savedNote
  );
}

export async function moveManyTo(
  items: TreeItemRef[],
  targetCollectionId: string | null
): Promise<api.BatchCounts> {
  await saveEditorsBeforeTrashing(targetCollectionId);
  return changeTree(() => api.moveMany(items, targetCollectionId), rowsOf);
}

export async function setNoteBody(
  id: string,
  body: string,
  recoveryToken?: string,
  baseRevision?: number
): Promise<api.SavedNote> {
  const input = {
    id,
    body,
    ...(baseRevision === undefined ? {} : { base_revision: baseRevision })
  };
  const saved = recoveryToken
    ? await api.saveNote(input, recoveryToken)
    : await api.saveNote(input);
  markNoteSaved(id);
  if (inFlight) await loadTree();
  return saved;
}

/**
 * Mark or unmark a favourite and patch the in-memory summary, so a star
 * toggle shows at once without a tree refetch. Favourites are the account's
 * own and sync through its vault, never through a shared folder.
 */
export async function setNoteFavourite(
  id: string,
  favourite: boolean
): Promise<void> {
  await api.setNoteFavourite(id, favourite);
  const existing = tree.notesById[id];
  if (existing) {
    tree.patchNote(id, { ...existing, favourite });
  }
  broadcastTreeChange();
  if (inFlight) await loadTree();
}

/**
 * Replace the tag list on a note. Optimistic — patches the in-memory summary
 * so the metadata panel updates without a full tree refetch. Tags are
 * normalized (trimmed + de-duped) before persisting.
 */
export async function setNoteTags(id: string, tags: string[]): Promise<void> {
  const normalized = normalizeTags(tags);
  await api.saveNote({ id, tags: normalized });
  const existing = tree.notesById[id];
  if (existing) {
    tree.patchNote(id, {
      ...existing,
      tags: normalized,
      modified: new Date().toISOString()
    });
  }
  broadcastTreeChange();
  if (inFlight) await loadTree();
}

/**
 * Add a tag to a note (no-op if the note already has it). Whitespace-only
 * tag names are rejected.
 */
export async function addNoteTag(id: string, tag: string): Promise<void> {
  const normalized = normalizeTagPath(tag);
  if (!normalized) return;
  const existing = tree.notesById[id];
  if (!existing) return;
  if (existing.tags.includes(normalized)) return;
  await setNoteTags(id, [...existing.tags, normalized]);
}

/** Remove a tag from a note. Silent no-op if it isn't present. */
export async function removeNoteTag(id: string, tag: string): Promise<void> {
  const existing = tree.notesById[id];
  if (!existing) return;
  if (!existing.tags.includes(tag)) return;
  await setNoteTags(
    id,
    existing.tags.filter((t) => t !== tag)
  );
}

/**
 * Every distinct tag currently in use across all (non-trashed) notes,
 * sorted case-insensitively. Used by the tag picker to surface previously
 * created tags for re-use.
 */
export function allTagsInUse(): string[] {
  return [...tagsInUse()].sort(compareLabels);
}

/** The distinct tags on non-trashed notes, unsorted. */
export function tagsInUse(): Set<string> {
  const set = new Set<string>();
  for (const n of Object.values(tree.notesById)) {
    if (n.trashed) continue;
    for (const t of n.tags) set.add(t);
  }
  return set;
}

/**
 * Canonical tag form. Nested tags use "/" as the segment separator
 * (Obsidian convention); each segment is trimmed and empty segments are
 * dropped, so " work / urgent " collapses to "work/urgent" and "work//foo"
 * collapses to "work/foo".
 */
export function normalizeTagPath(raw: string): string {
  return raw
    .split('/')
    .map((s) => s.trim())
    .filter((s) => s.length > 0)
    .join('/');
}

function normalizeTags(tags: string[]): string[] {
  const out: string[] = [];
  const seen = new Set<string>();
  for (const raw of tags) {
    const t = normalizeTagPath(raw);
    if (!t) continue;
    if (seen.has(t)) continue;
    seen.add(t);
    out.push(t);
  }
  return out;
}

// ---------- Collections ----------

export async function createCollectionIn(
  parentId: string | null,
  name: string
): Promise<string> {
  const c = await changeTree(async () => {
    const folder = await api.createCollection({
      name,
      parent_collection_id: parentId
    });
    keepCreatedFolder(folder.id);
    return folder;
  }, savedFolder);
  return c.id;
}

export async function renameCollection(
  id: string,
  name: string
): Promise<void> {
  await changeTree(() => api.updateCollection({ id, name }), savedFolder);
}

export async function moveCollectionTo(
  collectionId: string,
  targetCollectionId: string | null
): Promise<void> {
  await moveManyTo([{ kind: 'folder', id: collectionId }], targetCollectionId);
}

/** Put a folder in the trash where it is, with what is in it. */
export async function trashCollection(id: string): Promise<void> {
  await trashMany([{ kind: 'folder', id }]);
}

/**
 * Leave a folder that was shared with the current user: relinquishes membership
 * server-side and purges the locally-pulled subtree, then refreshes the tree so
 * the folder disappears from the "Shared" view.
 */
export async function leaveSharedCollection(id: string): Promise<void> {
  await api.leaveSharedCollection(id);
  broadcastTreeChange();
  await loadTree();
}

/**
 * Stop sharing a folder the current user owns. The folder stays (as a personal
 * folder); recipients lose access. Refreshes the tree so the shared-by-me badge
 * clears.
 */
export async function stopSharingCollection(id: string): Promise<void> {
  await api.stopSharingCollection(id);
  broadcastTreeChange();
  await loadTree();
}

/**
 * Put notes and folders in the trash where they are. An open editor turns
 * read-only once its note is in the trash, and a read-only editor saves
 * nothing, not even on close. So whatever the editors still hold is saved
 * first.
 */
export async function trashMany(
  items: TreeItemRef[]
): Promise<api.BatchCounts> {
  await flushPendingEditorSaves();
  return changeTree(() => api.trashMany(items), rowsOf);
}

// ---------- Trash actions (operate on items already inside trash) ----------

/** Take a note out of the trash, see `restore_many_items` in Rust. */
export async function restoreNote(id: string): Promise<void> {
  await restoreMany([{ kind: 'note', id }]);
}

/** Permanently delete a note from the database. */
export async function purgeNote(id: string): Promise<void> {
  await purgeMany([{ kind: 'note', id }]);
}

/** Take a folder out of the trash, see `restore_many_items` in Rust. */
export async function restoreCollection(id: string): Promise<void> {
  await restoreMany([{ kind: 'folder', id }]);
}

/** Permanently delete a folder (cascades to its notes via FK). */
export async function purgeCollection(id: string): Promise<void> {
  await purgeMany([{ kind: 'folder', id }]);
}

export function restoreMany(items: TreeItemRef[]): Promise<api.BatchCounts> {
  return changeTree(() => api.restoreMany(items), rowsOf);
}

export function purgeMany(items: TreeItemRef[]): Promise<api.BatchCounts> {
  return changeTree(() => api.purgeMany(items), rowsOf);
}

/**
 * Permanently delete everything in the trash this account may purge, or only
 * `notes`: those a tag filter shows.
 */
export async function emptyTrash(
  notes?: TreeItemRef[] | null
): Promise<api.TrashCounts> {
  if (notes) return purgeMany(notes);
  const result = await api.emptyTrashCmd();
  broadcastTreeChange();
  await loadTree();
  return result;
}

// ---------- Changes made in another window ----------

export interface NoteChange {
  id: string;
  title?: string;
  modified: string;
}

/**
 * Patch a note's title and `modified` stamp in place. Used for this
 * window's own saves and for those another window announces: a note
 * window keeps its own copy of the tree, so without this the main window
 * shows the old title and timestamp until it reloads.
 */
export function applyNoteChange(change: NoteChange): void {
  const existing = tree.notesById[change.id];
  if (!existing) return;
  const modifiedOnly = change.title === undefined;
  tree.patchNote(
    change.id,
    {
      ...existing,
      ...(modifiedOnly ? {} : { title: change.title }),
      modified: change.modified
    },
    modifiedOnly
  );
  if (change.title !== undefined)
    tree.tree = renameNode(tree.tree, change.id, change.title);
  // The load that runs may have read the vault before this change.
  if (inFlight) void loadTree();
}

/** Stamp `modified` after an editor saved a note, in every window. */
export function markNoteSaved(id: string): void {
  const change = { id, modified: new Date().toISOString() };
  applyNoteChange(change);
  broadcastNoteChange(change);
}

function broadcastNoteChange(change: NoteChange): void {
  // Best-effort. This window receives it too and applies the same values.
  void emit(TauriEventName.NoteSummaryChanged, change).catch((err) =>
    console.debug('[tree] note change broadcast failed', err)
  );
}

const thisWindow = Math.random();
let changedElsewhere = false;

/**
 * Another window changed the tree, which this one shows from its next load
 * on. Until then `changeTree` cannot patch: a note moved out of a folder in
 * the other window is still inside it here.
 */
export function applyTreeChange(change: { window: number }): void {
  if (change.window !== thisWindow) changedElsewhere = true;
}

function broadcastTreeChange(): void {
  void emit(TauriEventName.TreeChanged, { window: thisWindow }).catch((err) =>
    console.debug('[tree] tree change broadcast failed', err)
  );
}

// ---------- Internal: tree patches for optimistic updates ----------

/** `nodes` with the note renamed, copying only the path to it. */
function renameNode(nodes: TreeNode[], id: string, name: string): TreeNode[] {
  for (let i = 0; i < nodes.length; i++) {
    const node = nodes[i];
    let next: TreeNode | null = null;
    if (node.kind === 'note') {
      if (node.id === id) next = { ...node, name };
    } else {
      const children = renameNode(node.children, id, name);
      if (children !== node.children) next = { ...node, children };
    }
    if (next) {
      const copy = nodes.slice();
      copy[i] = next;
      return copy;
    }
  }
  return nodes;
}

/** The rows a command changed and the ids of those it removed. */
type ChangedRows = Pick<TreeChange, 'changed' | 'removed'>;

const rowsOf = (change: TreeChange): ChangedRows => change;

function savedNote(note: api.SavedNote): ChangedRows {
  const { body: _body, yrs_state: _state, ...summary } = note;
  return {
    changed: { collections: [], notes: [summary] },
    removed: { collections: [], notes: [] }
  };
}

function savedFolder(folder: Collection): ChangedRows {
  return {
    changed: { collections: [folder], notes: [] },
    removed: { collections: [], notes: [] }
  };
}

/**
 * Run a command that changes the vault and show the rows it answers with,
 * without reading every note again. The answer is only as new as the
 * command: when a load or another change ran next to it, either could be the
 * newer one, so the tree reloads. It does after a change in another window
 * too, see `applyTreeChange`.
 */
async function changeTree<T>(
  command: () => Promise<T>,
  rows: (answer: T) => ChangedRows
): Promise<T> {
  const before = tree.revision;
  const answer = await command();
  broadcastTreeChange();
  // `ready` only means a load attempt completed, even if it failed.
  const reload =
    inFlight ||
    changedElsewhere ||
    !tree.ready ||
    tree.error !== null ||
    tree.revision !== before ||
    !showChange(rows(answer));
  if (reload) await loadTree();
  return answer;
}

/** False when a row is in a folder this window has not loaded yet. */
function showChange({ changed, removed }: ChangedRows): boolean {
  const next = composeTree(
    withChanges(tree.collectionsById, changed.collections, removed.collections),
    withChanges(tree.notesById, changed.notes, removed.notes)
  );
  const known = (row: Collection | NoteSummary) =>
    row.parent_collection_id === null ||
    row.parent_collection_id in next.collectionsById;
  if (!changed.collections.every(known) || !changed.notes.every(known)) {
    return false;
  }
  show(next);
  return true;
}

function withChanges<T extends { id: string }>(
  byId: Record<string, T>,
  changed: T[],
  removed: string[]
): T[] {
  const now = new Map(changed.map((row) => [row.id, row]));
  const gone = new Set(removed);
  const rows: T[] = [];
  for (const row of Object.values(byId)) {
    if (!gone.has(row.id)) rows.push(now.get(row.id) ?? row);
    now.delete(row.id);
  }
  return [...rows, ...now.values()];
}
