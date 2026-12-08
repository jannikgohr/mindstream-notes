/**
 * Data plugins keep on notes. Mirror of `plugin_data.rs` in storage-core.
 * The note details list and remove it in both hosts; the subject and the
 * write are called only by the browser plugin host, since the app's backend
 * runs plugins itself.
 */

import {
  assertRecord,
  assertString,
  assertVoid,
  invokeOrFallback,
  TauriCommandName
} from './core';
import { mockApi } from './mock-store';

/** The calling plugin's data on the note a call is about. */
export interface NoteDataSubject {
  noteId: string;
  editable: boolean;
  /** Key to JSON text. */
  entries: Record<string, string>;
}

export type NoteDataWriteOutcome =
  | 'written'
  | 'gone'
  | 'read-only'
  | 'too-large';

/** One plugin's data on a note. */
export interface CarriedNoteData {
  pluginId: string;
  keys: number;
  bytes: number;
}

export function noteDataCarried(noteId: string): Promise<CarriedNoteData[]> {
  return invokeOrFallback(
    TauriCommandName.NoteDataCarried,
    { noteId },
    () => [],
    (value) => {
      if (!Array.isArray(value))
        throw new Error('note_data_carried response must be an array');
      return value.map((item) => {
        const r = assertRecord(item, 'note_data_carried item');
        return {
          pluginId: assertString(r.pluginId, 'pluginId'),
          keys: Number(r.keys),
          bytes: Number(r.bytes)
        };
      });
    }
  );
}

export function noteDataRemove(
  noteId: string,
  pluginId: string
): Promise<void> {
  return invokeOrFallback(
    TauriCommandName.NoteDataRemove,
    { noteId, pluginId },
    () => undefined,
    (value) => assertVoid(value, 'note_data_remove response')
  );
}

// ---- Browser host only -------------------------------------------------

export function noteDataSubject(
  pluginId: string,
  noteId: string
): Promise<NoteDataSubject | null> {
  return invokeOrFallback(
    TauriCommandName.NoteDataSubject,
    { pluginId, noteId },
    () => null,
    (value) =>
      value === null
        ? null
        : (assertRecord(
            value,
            'note_data_subject response'
          ) as unknown as NoteDataSubject)
  );
}

/** One value `note-data.find` can find. */
export interface IndexedNoteData {
  noteId: string;
  key: string;
  /** A JSON string or number. */
  json: string;
}

/** The plugin's findable values, ordered by key, value and note. */
export function noteDataIndex(pluginId: string): Promise<IndexedNoteData[]> {
  return invokeOrFallback(
    TauriCommandName.NoteDataIndex,
    { pluginId },
    () => mockApi.noteDataIndex(pluginId),
    (value) => {
      if (!Array.isArray(value))
        throw new Error('note_data_index response must be an array');
      return value as IndexedNoteData[];
    }
  );
}

/**
 * The plugin's oldest note outside the trash whose value under `key` is
 * `json`, or null. Leaves out folders other accounts shared.
 */
export function noteDataLookup(
  pluginId: string,
  key: string,
  json: string
): Promise<string | null> {
  return invokeOrFallback(
    TauriCommandName.NoteDataLookup,
    { pluginId, key, json },
    () => mockApi.noteDataLookup(pluginId, key, json),
    (value) =>
      value === null ? null : assertString(value, 'note_data_lookup response')
  );
}

/** `[key, value]` pairs, where a null value deletes the key. */
export function noteDataWrite(
  pluginId: string,
  noteId: string,
  writes: [string, string | null][]
): Promise<NoteDataWriteOutcome> {
  return invokeOrFallback(
    TauriCommandName.NoteDataWrite,
    { pluginId, noteId, writes },
    () => 'gone' as const,
    (value) =>
      assertString(value, 'note_data_write response') as NoteDataWriteOutcome
  );
}
