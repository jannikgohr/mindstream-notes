/**
 * Asset API. Mirror of src-tauri/src/assets/mod.rs.
 *
 * Assets are byte blobs (images, files) owned by notes. Each asset is
 * keyed by its space and a client-generated id (`asset_<uuid>`) that never
 * changes, so a note finds an attachment by its own id and the asset id, in
 * the note's space. Editors store app-owned asset URLs in note content /
 * state, and resolvers materialise them back via `fetchDrawingAsset`.
 *
 * A new row needs pushing (`rev > pushed_rev`), so the next sync uploads it.
 */

import {
  assertBoolean,
  assertNumber,
  assertNumberArray,
  assertRecord,
  assertString,
  TauriCommandName,
  invokeFile,
  invokeOrFallback,
  optionalString,
  invokeTauri,
  isTauri
} from './core';
import { mockApi } from './mock-store';
import { parseNote, type Note } from './notes';

export interface AssetSummary {
  id: string;
  /**
   * The note that created this asset — an anchor, not a lifetime. An asset's
   * bytes are freed when nothing references it any more (Rust's `asset_refs`
   * table), so this is `null` for a blob whose creator was deleted while
   * another note still uses it.
   */
  owning_note_id: string | null;
  mime_type: string;
  size: number;
  created: string;
  modified: string;
  pushed: boolean;
}

export interface Asset extends AssetSummary {
  /** The caller's own copy, free to transfer elsewhere. */
  bytes: Uint8Array<ArrayBuffer>;
}

export interface UploadAssetInput {
  owning_note_id: string;
  mime_type: string;
  file: Blob;
}

export interface ImportPdfNoteInput {
  title?: string;
  parent_collection_id?: string | null;
  file: Blob;
  tags?: string[];
}

export interface ImportInkPdfNoteInput {
  title?: string;
  parent_collection_id?: string | null;
  bytes: number[];
  asset_id: string;
  yrs_state: number[];
}

async function readFile(file: Blob): Promise<Uint8Array> {
  return new Uint8Array(await file.arrayBuffer());
}

export async function uploadDrawingAsset(
  input: UploadAssetInput
): Promise<AssetSummary> {
  const { file, ...metadata } = input;
  if (isTauri())
    return parseAssetSummary(
      await invokeFile(
        TauriCommandName.UploadAssetBytes,
        metadata,
        await readFile(file)
      )
    );
  return invokeOrFallback(
    TauriCommandName.UploadDrawingAsset,
    { input: metadata },
    () => mockApi.uploadDrawingAsset(input),
    parseAssetSummary,
    file
  );
}

/**
 * Copy the attachments `text` shows from the space of the note it was taken
 * from to the space of the note it is about to go into. Resolves to whether
 * one of them has yet to arrive on this device.
 */
export function bringInsertedAssets(
  noteId: string,
  sourceNoteId: string,
  text: string
): Promise<boolean> {
  return invokeOrFallback<boolean>(
    TauriCommandName.BringInsertedAssets,
    { noteId, sourceNoteId, text },
    () => mockApi.bringInsertedAssets(),
    (value) => assertBoolean(value, 'bring_inserted_assets response')
  );
}

export async function importPdfNote(input: ImportPdfNoteInput): Promise<Note> {
  const { file, ...metadata } = input;
  if (isTauri())
    return parseNote(
      await invokeFile(
        TauriCommandName.ImportPdfNoteBytes,
        metadata,
        await readFile(file)
      )
    );
  return invokeOrFallback(
    TauriCommandName.ImportPdfNote,
    { input: metadata },
    () => mockApi.importPdfNote(input),
    parseNote,
    file
  );
}

/** The attachment `id` as the note `noteId` shows it. */
export async function fetchAssetBytes(
  noteId: string,
  id: string,
  mimeType?: string
): Promise<Uint8Array> {
  if (!isTauri()) {
    const asset = await fetchDrawingAsset(noteId, id);
    if (mimeType && asset.mime_type !== mimeType)
      throw new Error('Stored file has an unexpected type.');
    return asset.bytes;
  }
  // Mobile Tauri bridges may return a number array instead of an ArrayBuffer.
  return new Uint8Array(
    await invokeTauri<ArrayBuffer | number[]>(
      TauriCommandName.FetchAssetBytes,
      {
        noteId,
        id,
        mimeType
      }
    )
  );
}

export function importInkPdfNote(input: ImportInkPdfNoteInput): Promise<Note> {
  return invokeOrFallback<Note>(
    TauriCommandName.ImportInkPdfNote,
    { input },
    () => mockApi.importInkPdfNote(input),
    parseNote
  );
}

/** The attachment `id` as the note `noteId` shows it. */
export function fetchDrawingAsset(noteId: string, id: string): Promise<Asset> {
  return invokeOrFallback<Asset>(
    TauriCommandName.FetchDrawingAsset,
    { noteId, id },
    () => mockApi.fetchDrawingAsset(noteId, id),
    parseAsset
  );
}

export function sweepUnreferencedMarkdownAssets(): Promise<number> {
  return invokeOrFallback<number>(
    TauriCommandName.SweepUnreferencedMarkdownAssets,
    {},
    () => Promise.resolve(0),
    (value) =>
      assertNumber(value, 'sweep_unreferenced_markdown_assets response')
  );
}

function parseAssetSummary(value: unknown): AssetSummary {
  const raw = assertRecord(value, 'asset');
  return {
    id: assertString(raw.id, 'asset.id'),
    owning_note_id: optionalString(raw.owning_note_id, 'asset.owning_note_id'),
    mime_type: assertString(raw.mime_type, 'asset.mime_type'),
    size: assertNumber(raw.size, 'asset.size'),
    created: assertString(raw.created, 'asset.created'),
    modified: assertString(raw.modified, 'asset.modified'),
    pushed: assertBoolean(raw.pushed, 'asset.pushed')
  };
}

function parseAsset(value: unknown): Asset {
  const raw = assertRecord(value, 'asset');
  return {
    ...parseAssetSummary(value),
    // The app answers in JSON, the browser vault with the bytes themselves.
    bytes:
      raw.bytes instanceof Uint8Array
        ? (raw.bytes as Uint8Array<ArrayBuffer>)
        : new Uint8Array(assertNumberArray(raw.bytes, 'asset.bytes'))
  };
}
