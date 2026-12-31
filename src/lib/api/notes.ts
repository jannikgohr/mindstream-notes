/**
 * Notes API. Mirror of src-tauri/src/notes/mod.rs.
 *
 * Bodies are lazy: list_notes returns summaries (no body); load_note
 * fetches the full note + body on demand. Soft-delete via trash_note.
 */

import { afterSaves, trackSave } from '$lib/notes/pending-saves';
import { currentNoteId } from '$lib/notes/replaced-ids';
import { isAndroid } from '$lib/platform';
import {
  assertBoolean,
  assertNumber,
  assertNumberArray,
  assertRecord,
  assertString,
  assertStringArray,
  assertVoid,
  TauriCommandName,
  invokeFile,
  invokeOrFallback,
  isTauri,
  optionalString
} from './core';
import { mockApi } from './mock-store';

/**
 * Editor-kind discriminator. The frontend uses this to pick which editor
 * component to render for a given note. Add a new value here AND on the
 * Rust side (notes::default_note_kind / NotePayload.note_kind) when
 * introducing a new editor variant.
 *
 *   markdown — Crepe / y-prosemirror text editor (the original kind)
 *   freeform — Excalidraw canvas backed by granular Y.Doc scene state
 *   ink      — shared Pointer Events handwriting editor, with explicit pages,
 *              page-local strokes, and optional PDF background assets.
 *   pdf      — imported PDF binary stored as an app-owned asset, with
 *              yrs_state holding collaborative annotations and shared ink.
 *   kanban   — SVAR Kanban board whose columns/cards live directly in the
 *              note's Y.Doc (yrs_state), synced like any collaborative doc.
 */
export enum NoteKindEnum {
  Markdown = 'markdown',
  Freeform = 'freeform',
  Ink = 'ink',
  Pdf = 'pdf',
  Kanban = 'kanban'
}

export type BuiltInNoteKind = `${NoteKindEnum}`;
export type PluginNoteKind = `plugin.${string}`;
export type NoteKind = BuiltInNoteKind | PluginNoteKind;

/**
 * The full set of editor kinds this app version knows how to render.
 * If a synced note arrives with a kind not in this list — typically
 * because a newer app version on another device introduced it —
 * dispatch sites render `UnknownNoteKindError` instead of silently
 * falling back to the markdown editor, which would corrupt the
 * note's `body` on the next save.
 *
 * Keep this in sync with the `NoteKind` union above and with the
 * matching `default_note_kind` / supported list in
 * src-tauri/src/notes/mod.rs.
 */
export const KNOWN_NOTE_KINDS = [
  NoteKindEnum.Markdown,
  NoteKindEnum.Freeform,
  NoteKindEnum.Ink,
  NoteKindEnum.Pdf,
  NoteKindEnum.Kanban
] as const;

/** Narrows an arbitrary string (e.g. from a remote-synced row) into
 *  the typed `NoteKind` union. */
export function isKnownNoteKind(
  kind: string | undefined | null
): kind is BuiltInNoteKind {
  switch (kind) {
    case NoteKindEnum.Markdown:
    case NoteKindEnum.Freeform:
    case NoteKindEnum.Ink:
    case NoteKindEnum.Pdf:
    case NoteKindEnum.Kanban:
      return true;
    default:
      return false;
  }
}

function isNoteKindSegment(segment: string): boolean {
  return /^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/.test(segment);
}

export function isPluginNoteKind(
  kind: string | undefined | null
): kind is PluginNoteKind {
  if (typeof kind !== 'string' || kind.length > 160) return false;
  if (!kind.startsWith('plugin.')) return false;
  const segments = kind.slice('plugin.'.length).split('.');
  return segments.length >= 3 && segments.every(isNoteKindSegment);
}

export interface PluginNoteKindParts {
  pluginId: string;
  localKindId: string;
}

/** Recover the owning plugin from a stored plugin note kind. */
export function parsePluginNoteKind(
  kind: string | undefined | null
): PluginNoteKindParts | null {
  if (!isPluginNoteKind(kind)) return null;
  const segments = kind.slice('plugin.'.length).split('.');
  const localKindId = segments.pop();
  if (!localKindId) return null;
  return { pluginId: segments.join('.'), localKindId };
}

export function isSupportedNoteKind(
  kind: string | undefined | null
): kind is NoteKind {
  return isKnownNoteKind(kind) || isPluginNoteKind(kind);
}

function assertNoteKind(value: unknown, context: string): NoteKind {
  const kind = assertString(value, context);
  if (!isSupportedNoteKind(kind))
    throw new Error(`${context} is not a supported note kind`);
  return kind;
}

export interface NoteSummary {
  id: string;
  parent_collection_id: string | null;
  title: string;
  position: number;
  created: string;
  modified: string;
  tags: string[];
  trashed: boolean;
  /** The space the note belongs to: `vault`, or a shared folder's id (the
   *  `share_id` of that folder's top). Who may restore or purge the note
   *  goes by it, not by the folder the note is in. */
  space_id?: string;
  favourite: boolean;
  /**
   * True once the note has been pushed to the remote at least once
   * (i.e. it has an etebase Item UID). NoteEditor watches this to
   * (re-)attach the live-collab provider as soon as a freshly-created
   * note's first sync completes.
   */
  pushed: boolean;
  /**
   * Editor-kind discriminator. Lives on the summary (not just the full
   * note) so dispatch / file-tree icons can branch without loading the
   * body. Defaults to 'markdown' for old data that pre-dates the column.
   */
  note_kind: NoteKind;
  /** Made by a newer version of the app in a shape this one cannot write:
   *  it opens read-only, with a request to update. */
  newer_version?: boolean;
  /** A Markdown note kept as a Folio block tree, edited in the Folio editor. */
  folio?: boolean;
}

export interface Note extends NoteSummary {
  body: string;
  /**
   * Encoded yjs Doc state. Empty for never-edited notes. The editor
   * applies this to its y-prosemirror Doc on open. Carried as a JSON
   * number array — wasteful for large docs but avoids a base64 hop.
   */
  yrs_state: number[];
  /**
   * The number of the note's latest change to its title or content. An
   * editor hands it back as `UpdateNoteInput.base_revision`. Absent in the
   * mock store, which does not check it.
   */
  revision?: number;
}

/** What a save answers. */
export interface SavedNote extends Omit<Note, 'yrs_state'> {
  /**
   * Absent when the state sent is what was stored. Otherwise the stored one:
   * after a merge, the editor has to take it in before it saves again.
   */
  yrs_state?: number[];
}

export interface CreateNoteInput {
  title?: string;
  body?: string;
  parent_collection_id?: string | null;
  /** Defaults to 'markdown' server-side when omitted. */
  note_kind?: NoteKind;
  tags?: string[];
  /** One plugin's data, key to JSON text, written with the note. */
  plugin_data?: { plugin_id: string; entries: Record<string, string> };
  /** Make a Markdown note a Folio note, seeded from `body`. */
  folio?: boolean;
}

export interface UpdateNoteInput {
  id: string;
  title?: string;
  body?: string;
  /**
   * Set to `null` to move to root, omit to leave parent unchanged.
   * (The Rust side sees this as Option<Option<String>>.)
   */
  parent_collection_id?: string | null;
  position?: number;
  tags?: string[];
  /**
   * When the live editor is the source of truth, it ships its computed
   * yjs state alongside the rendered markdown so Rust skips the
   * markdown-diff path. A Markdown note that has a state refuses a body
   * without one.
   */
  yrs_state?: number[] | Uint8Array;
  /**
   * The `Note.revision` this edit was made from. If the note has changed
   * since, a state is merged with the stored one and a body alone is
   * refused with the reason `stale_note` (see `$lib/notes/remote-change`).
   * Without it the save replaces what is there.
   */
  base_revision?: number;
  /** The version `yrs_state` is of, from an editor that converted the note. */
  payload_schema?: number;
}

export function listNotes(includeTrashed = false): Promise<NoteSummary[]> {
  return invokeOrFallback<NoteSummary[]>(
    TauriCommandName.ListNotes,
    { includeTrashed },
    () => mockApi.listNotes(includeTrashed),
    parseNoteSummaries
  );
}

export function loadNote(id: string): Promise<Note> {
  assertNonEmptyString(id, 'loadNote.id');
  return afterSaves(id, () =>
    invokeOrFallback<Note>(
      TauriCommandName.LoadNote,
      { id },
      () => mockApi.loadNote(id),
      parseNote
    )
  );
}

/** A Markdown note's links to other notes, as of its `modified`. */
export interface NoteLinks {
  id: string;
  modified: string;
  targets: string[];
}

/** Which of `ids` name a note deleted for good that this device has no row of. */
export function deletedNotesAmong(ids: string[]): Promise<string[]> {
  return invokeOrFallback<string[]>(
    TauriCommandName.DeletedNotesAmong,
    { ids },
    async () => [],
    (value) => assertStringArray(value, 'deleted notes')
  );
}

/** Which notes' links to read: those `of`, and those linking to one in `linkingTo`. */
export interface NoteLinksAround {
  of: string[];
  linkingTo: string[];
}

/**
 * The links of the Markdown notes outside the trash, in one read: every
 * one of them, or with `around` only those it names.
 */
export function listNoteLinks(around?: NoteLinksAround): Promise<NoteLinks[]> {
  return invokeOrFallback<NoteLinks[]>(
    TauriCommandName.ListNoteLinks,
    around ? { around } : {},
    () => mockApi.listNoteLinks(around),
    (value) => {
      if (!Array.isArray(value))
        throw new Error('list_note_links response must be an array');
      return value.map((item) => {
        const raw = assertRecord(item, 'note links');
        return {
          id: assertString(raw.id, 'note links.id'),
          modified: assertString(raw.modified, 'note links.modified'),
          targets: assertStringArray(raw.targets, 'note links.targets')
        };
      });
    }
  );
}

/** `sourceNoteId` is the note the body was made from, such as a template. A
 *  board, drawing, handwritten note or PDF gets a copy of its document instead
 *  of the body. In another space, the new note gets copies of the attachments
 *  it shows. */
export function createNote(
  input: CreateNoteInput,
  sourceNoteId?: string
): Promise<Note> {
  assertCreateNoteInput(input);
  return invokeOrFallback<Note>(
    TauriCommandName.CreateNote,
    { input, ...(sourceNoteId ? { sourceNoteId } : {}) },
    () => mockApi.createNote(input, sourceNoteId),
    parseNote
  );
}

export function saveNote(
  input: UpdateNoteInput,
  recoveryToken?: string
): Promise<SavedNote> {
  assertUpdateNoteInput(input);
  return trackSave(input.id, () => sendSave(input, recoveryToken));
}

function sendSave(
  input: UpdateNoteInput,
  recoveryToken?: string
): Promise<SavedNote> {
  // An editor still open on a note a sync replaced with its copy. The copy
  // has a revision of its own: a state is merged into it whatever the base,
  // and a body alone is applied to it as an edit.
  const id = currentNoteId(input.id);
  if (id !== input.id) {
    input = { ...input, id };
    if (input.yrs_state === undefined) delete input.base_revision;
  }
  const { yrs_state, ...rest } = input;
  if (isTauri() && yrs_state instanceof Uint8Array) {
    // Android's bridge would expand the body along with the state.
    if (!isAndroid())
      return invokeFile<unknown>(
        TauriCommandName.SaveNoteBytes,
        rest,
        yrs_state
      ).then(parseSavedNote);
    input = { ...rest, yrs_state: Array.from(yrs_state) };
  }
  return invokeOrFallback<SavedNote>(
    TauriCommandName.SaveNote,
    { input, ...(recoveryToken ? { recoveryToken } : {}) },
    () => mockApi.saveNote(input),
    parseSavedNote
  );
}

/** Make a Markdown note a Folio note (`folio`), or a classic one again. */
export function convertNote(id: string, folio: boolean): Promise<Note> {
  assertNonEmptyString(id, 'convertNote.id');
  return invokeOrFallback<Note>(
    TauriCommandName.ConvertNote,
    { id, folio },
    () => Promise.reject(new Error('Converting a note needs the app')),
    parseNote
  );
}

export function trashNote(id: string): Promise<void> {
  assertNonEmptyString(id, 'trashNote.id');
  return invokeOrFallback<void>(
    TauriCommandName.TrashNote,
    { id },
    () => mockApi.trashNote(id),
    (value) => assertVoid(value, 'trash_note response')
  );
}

export function restoreNote(id: string): Promise<void> {
  assertNonEmptyString(id, 'restoreNote.id');
  return invokeOrFallback<void>(
    TauriCommandName.RestoreNote,
    { id },
    () => mockApi.restoreNote(id),
    (value) => assertVoid(value, 'restore_note response')
  );
}

export function purgeNote(id: string): Promise<void> {
  assertNonEmptyString(id, 'purgeNote.id');
  return invokeOrFallback<void>(
    TauriCommandName.PurgeNote,
    { id },
    () => mockApi.purgeNote(id),
    (value) => assertVoid(value, 'purge_note response')
  );
}

/**
 * Mark a note as one of this account's favourites, or unmark it. A favourite
 * is the account's own, so a note in a read-only share can be marked too.
 */
export function setNoteFavourite(
  id: string,
  favourite: boolean
): Promise<void> {
  assertNonEmptyString(id, 'setNoteFavourite.id');
  return invokeOrFallback<void>(
    TauriCommandName.SetNoteFavourite,
    { id, favourite },
    () => mockApi.setNoteFavourite(id, favourite),
    (value) => assertVoid(value, 'set_note_favourite response')
  );
}

/**
 * Back-compat: the old callsites passed { id, title, body }. Map it onto
 * the new UpdateNoteInput shape so existing code continues to compile.
 */
export interface LegacyNotePayload {
  id: string;
  title: string;
  body: string;
}

function assertNonEmptyString(value: string, context: string): void {
  if (typeof value !== 'string' || value.trim() === '') {
    throw new Error(`${context} must be a non-empty string`);
  }
}

function assertCreateNoteInput(input: CreateNoteInput): void {
  if (input.title !== undefined && typeof input.title !== 'string') {
    throw new Error('CreateNoteInput.title must be a string');
  }
  if (input.body !== undefined && typeof input.body !== 'string') {
    throw new Error('CreateNoteInput.body must be a string');
  }
  if (
    input.parent_collection_id !== undefined &&
    input.parent_collection_id !== null &&
    typeof input.parent_collection_id !== 'string'
  ) {
    throw new Error(
      'CreateNoteInput.parent_collection_id must be a string or null'
    );
  }
  if (input.note_kind !== undefined && !isSupportedNoteKind(input.note_kind)) {
    throw new Error('CreateNoteInput.note_kind is not a supported note kind');
  }
  if (
    input.tags !== undefined &&
    (!Array.isArray(input.tags) ||
      input.tags.some((t) => typeof t !== 'string'))
  ) {
    throw new Error('CreateNoteInput.tags must be an array of strings');
  }
}

function assertUpdateNoteInput(input: UpdateNoteInput): void {
  assertNonEmptyString(input.id, 'UpdateNoteInput.id');
  if (input.title !== undefined && typeof input.title !== 'string') {
    throw new Error('UpdateNoteInput.title must be a string');
  }
  if (input.body !== undefined && typeof input.body !== 'string') {
    throw new Error('UpdateNoteInput.body must be a string');
  }
  if (
    input.parent_collection_id !== undefined &&
    input.parent_collection_id !== null &&
    typeof input.parent_collection_id !== 'string'
  ) {
    throw new Error(
      'UpdateNoteInput.parent_collection_id must be a string or null'
    );
  }
  if (input.position !== undefined && !Number.isFinite(input.position)) {
    throw new Error('UpdateNoteInput.position must be finite');
  }
  if (input.tags !== undefined && !Array.isArray(input.tags)) {
    throw new Error('UpdateNoteInput.tags must be an array');
  }
  if (
    input.yrs_state !== undefined &&
    !Array.isArray(input.yrs_state) &&
    !(input.yrs_state instanceof Uint8Array)
  ) {
    throw new Error('UpdateNoteInput.yrs_state must be an array');
  }
}

const EMPTY_TAGS: string[] = Object.freeze([]) as unknown as string[];

export function parseNoteSummary(value: unknown): NoteSummary {
  const raw = assertRecord(value, 'NoteSummary');
  const rawTags = raw.tags;
  if (!Array.isArray(rawTags))
    throw new Error('NoteSummary.tags must be an array');
  for (let i = 0; i < rawTags.length; i++) {
    if (typeof rawTags[i] !== 'string') {
      throw new Error(`NoteSummary.tags[${i}] must be a string`);
    }
  }
  const summary: NoteSummary = {
    id: assertString(raw.id, 'NoteSummary.id'),
    parent_collection_id: optionalString(
      raw.parent_collection_id,
      'NoteSummary.parent_collection_id'
    ),
    title: assertString(raw.title, 'NoteSummary.title'),
    position: assertNumber(raw.position, 'NoteSummary.position'),
    created: assertString(raw.created, 'NoteSummary.created'),
    modified: assertString(raw.modified, 'NoteSummary.modified'),
    tags: rawTags.length === 0 ? EMPTY_TAGS : (rawTags as string[]),
    trashed: assertBoolean(raw.trashed, 'NoteSummary.trashed'),
    favourite: assertBoolean(raw.favourite, 'NoteSummary.favourite'),
    pushed: assertBoolean(raw.pushed, 'NoteSummary.pushed'),
    note_kind: assertNoteKind(raw.note_kind, 'NoteSummary.note_kind')
  };
  if (typeof raw.space_id === 'string') summary.space_id = raw.space_id;
  if (raw.newer_version === true) summary.newer_version = true;
  if (raw.folio === true) summary.folio = true;
  return summary;
}

/**
 * Validates a tree-snapshot note summary, restoring omitted default fields
 * from the compact `load_tree` wire format and interning repeated strings
 * (`parent_collection_id`, `space_id`, `note_kind`, timestamps, and tags)
 * into a uniform-shape object to minimize JS heap footprint on large vaults.
 */
export function parseTreeNoteSummary(
  value: unknown,
  intern: (s: string) => string
): NoteSummary {
  const raw = assertRecord(value, 'NoteSummary');
  const id = assertString(raw.id, 'NoteSummary.id');
  const parentRaw = optionalString(
    raw.parent_collection_id,
    'NoteSummary.parent_collection_id'
  );
  const parent = parentRaw === null ? null : intern(parentRaw);
  const title = assertString(raw.title, 'NoteSummary.title');
  const position =
    raw.position === undefined
      ? 0
      : assertNumber(raw.position, 'NoteSummary.position');
  const created = intern(assertString(raw.created, 'NoteSummary.created'));
  const modified =
    raw.modified === undefined
      ? created
      : intern(assertString(raw.modified, 'NoteSummary.modified'));
  let tags: string[];
  if (raw.tags === undefined) {
    tags = EMPTY_TAGS;
  } else {
    if (!Array.isArray(raw.tags))
      throw new Error('NoteSummary.tags must be an array');
    if (raw.tags.length === 0) {
      tags = EMPTY_TAGS;
    } else {
      for (let i = 0; i < raw.tags.length; i++) {
        if (typeof raw.tags[i] !== 'string') {
          throw new Error(`NoteSummary.tags[${i}] must be a string`);
        }
        raw.tags[i] = intern(raw.tags[i] as string);
      }
      tags = raw.tags as string[];
    }
  }
  const trashed =
    raw.trashed === undefined
      ? false
      : assertBoolean(raw.trashed, 'NoteSummary.trashed');
  const favourite =
    raw.favourite === undefined
      ? false
      : assertBoolean(raw.favourite, 'NoteSummary.favourite');
  const pushed =
    raw.pushed === undefined
      ? false
      : assertBoolean(raw.pushed, 'NoteSummary.pushed');
  const noteKind =
    raw.note_kind === undefined
      ? NoteKindEnum.Markdown
      : (intern(
          assertNoteKind(raw.note_kind, 'NoteSummary.note_kind')
        ) as NoteKind);
  const spaceId =
    raw.space_id === undefined
      ? 'vault'
      : intern(assertString(raw.space_id, 'NoteSummary.space_id'));

  const summary: NoteSummary = {
    id,
    parent_collection_id: parent,
    title,
    position,
    created,
    modified,
    tags,
    trashed,
    space_id: spaceId,
    favourite,
    pushed,
    note_kind: noteKind
  };
  if (raw.newer_version === true) summary.newer_version = true;
  if (raw.folio === true) summary.folio = true;
  return summary;
}

function parseSavedNote(value: unknown): SavedNote {
  const raw = assertRecord(value, 'Note');
  return {
    ...parseNoteSummary(raw),
    body: assertString(raw.body, 'Note.body'),
    ...(raw.yrs_state === undefined
      ? {}
      : { yrs_state: assertNumberArray(raw.yrs_state, 'Note.yrs_state') }),
    ...(typeof raw.revision === 'number' ? { revision: raw.revision } : {})
  };
}

export function parseNote(value: unknown): Note {
  const { yrs_state, ...note } = parseSavedNote(value);
  return { ...note, yrs_state: assertNumberArray(yrs_state, 'Note.yrs_state') };
}

function parseNoteSummaries(value: unknown): NoteSummary[] {
  if (!Array.isArray(value)) throw new Error('NoteSummary[] must be an array');
  return value.map(parseNoteSummary);
}
