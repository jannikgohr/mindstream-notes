/**
 * Items a sync could not read. Mirror of src-tauri/src/sync/quarantine.rs.
 *
 * A pull sets such an item aside and syncs the rest of its space. What this
 * device has of the item stays as it was. Someone who may write to the
 * space can put back the newest revision the server has that reads.
 */

import {
  assertBoolean,
  assertRecord,
  assertString,
  invokeTauri,
  isTauri,
  TauriCommandName
} from './core';

export type QuarantineReason = 'key' | 'meta' | 'kind' | 'content' | 'payload';

export interface QuarantinedItem {
  /** `null` for the vault, the shared folder's collection uid otherwise. */
  space: string | null;
  uid: string;
  reason: QuarantineReason;
  /** `note`, `folder`, `asset` or `signature`, when known. */
  kind: string | null;
  /** The revision that did not read deletes the item. */
  deleted: boolean;
  seen_at: string;
  /** The note this device has of it, or the note an attachment is in. */
  note_id: string | null;
  /** The folder this device has of it. */
  folder_id: string | null;
  title: string | null;
  /** The top folder of the shared folder it is in. `null` in the vault. */
  space_top: string | null;
  /** This account may put an older revision back. */
  writable: boolean;
}

export interface ReadableRevision {
  etag: string;
  kind: string;
  label: string | null;
  written_at: string | null;
  /** Already the item's current revision: nothing to put back. */
  current: boolean;
}

export async function listQuarantined(): Promise<QuarantinedItem[]> {
  if (!isTauri()) return [];
  const raw = await invokeTauri<unknown>(TauriCommandName.QuarantineList);
  if (!Array.isArray(raw)) throw new Error('quarantine list is not an array');
  return raw.map(parseItem);
}

export async function findReadableRevision(
  item: Pick<QuarantinedItem, 'space' | 'uid'>
): Promise<ReadableRevision | null> {
  const raw = await invokeTauri<unknown>(
    TauriCommandName.QuarantineFindReadable,
    { space: item.space, uid: item.uid }
  );
  if (raw === null || raw === undefined) return null;
  const record = assertRecord(raw, 'readable revision');
  return {
    etag: assertString(record.etag, 'readable revision.etag'),
    kind: assertString(record.kind, 'readable revision.kind'),
    label: optionalString(record.label, 'readable revision.label'),
    written_at: optionalString(
      record.written_at,
      'readable revision.written_at'
    ),
    current: assertBoolean(record.current, 'readable revision.current')
  };
}

export async function restoreRevision(
  item: Pick<QuarantinedItem, 'space' | 'uid'>,
  etag: string
): Promise<void> {
  await invokeTauri<unknown>(TauriCommandName.QuarantineRestore, {
    space: item.space,
    uid: item.uid,
    etag
  });
}

const REASONS: readonly QuarantineReason[] = [
  'key',
  'meta',
  'kind',
  'content',
  'payload'
];

function parseItem(value: unknown): QuarantinedItem {
  const raw = assertRecord(value, 'quarantined item');
  const reason = assertString(raw.reason, 'quarantined item.reason');
  if (!REASONS.includes(reason as QuarantineReason)) {
    throw new Error(`unknown quarantine reason ${reason}`);
  }
  return {
    space: optionalString(raw.space, 'quarantined item.space'),
    uid: assertString(raw.uid, 'quarantined item.uid'),
    reason: reason as QuarantineReason,
    kind: optionalString(raw.kind, 'quarantined item.kind'),
    deleted: assertBoolean(raw.deleted, 'quarantined item.deleted'),
    seen_at: assertString(raw.seen_at, 'quarantined item.seen_at'),
    note_id: optionalString(raw.note_id, 'quarantined item.note_id'),
    folder_id: optionalString(raw.folder_id, 'quarantined item.folder_id'),
    title: optionalString(raw.title, 'quarantined item.title'),
    space_top: optionalString(raw.space_top, 'quarantined item.space_top'),
    writable: assertBoolean(raw.writable, 'quarantined item.writable')
  };
}

function optionalString(value: unknown, context: string): string | null {
  if (value === null || value === undefined) return null;
  return assertString(value, context);
}
