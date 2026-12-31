/**
 * Asset-backed file store for Excalidraw scenes.
 *
 * Excalidraw hands us images as `BinaryFileData` whose `dataURL` is a base64
 * data URL — often megabytes. Persisting those into the scene's Y.Doc would
 * put the bytes inside the note's `yrs_state`, which every sync then ships in
 * full. That is exactly what the `assets` table exists to avoid for markdown
 * and ink images, so freeform images go the same way: bytes live in `assets`,
 * and the Y.Doc holds only a {@link PersistedFileRef}.
 *
 * Uploads are fire-and-forget. `onRefsChanged` fires when a new reference
 * lands so the caller can schedule a Y.Doc flush; a file whose upload has not
 * finished is simply absent from the next flush and gets written by a later
 * one. That keeps the flush path synchronous. One that finishes after the
 * drawing closed goes into the stored drawing by way of `storeLate`. One that
 * fails while the drawing is open leaves the drawing unsaved: `onFailed` asks
 * for a save, and every save tries again with `storeFailed`.
 */

import { fetchDrawingAsset, uploadDrawingAsset } from '$lib/api/assets';
import type {
  BinaryFileData,
  BinaryFiles,
  DataURL
} from '@excalidraw/excalidraw/types';
import { base64ToBytes, bytesToBase64 } from '$lib/editor/base64';
import { trackLateWrite } from '$lib/notes/pending-saves';
import { currentNoteId } from '$lib/notes/replaced-ids';
import {
  ImageNotStored,
  reportClosedUnsaved
} from '$lib/notes/save-failures.svelte';

/** What the Y.Doc stores in place of a file's bytes. */
export interface PersistedFileRef {
  assetId: string;
  mimeType: string;
  created: number;
  /** Excalidraw's own file version, kept so the write path can diff. */
  version?: number;
}

/**
 * Distinguishes a reference from a legacy inline `BinaryFileData`. Scenes
 * written before this change stored the whole file in the Y.Doc, and those
 * documents still exist.
 */
export function isPersistedFileRef(value: unknown): value is PersistedFileRef {
  if (!value || typeof value !== 'object') return false;
  const candidate = value as Partial<PersistedFileRef> & { dataURL?: unknown };
  return (
    typeof candidate.assetId === 'string' &&
    typeof candidate.mimeType === 'string' &&
    candidate.dataURL === undefined
  );
}

export function isLegacyInlineFile(value: unknown): value is BinaryFileData {
  return Boolean(
    value &&
    typeof value === 'object' &&
    typeof (value as BinaryFileData).dataURL === 'string'
  );
}

/** `data:<mime>;base64,<payload>` → raw bytes. Null for anything else. */
export function dataUrlToBytes(
  dataURL: string
): { bytes: Uint8Array<ArrayBuffer>; mimeType: string } | null {
  const match = /^data:([^;,]*);base64,(.*)$/s.exec(dataURL);
  if (!match) return null;
  const [, mimeType, payload] = match;
  try {
    return {
      bytes: base64ToBytes(payload),
      mimeType: mimeType || 'application/octet-stream'
    };
  } catch {
    return null;
  }
}

export function bytesToDataUrl(bytes: Uint8Array, mimeType: string): string {
  return `data:${mimeType};base64,${bytesToBase64(bytes)}`;
}

/**
 * Turn stored entries into the `BinaryFiles` Excalidraw renders from,
 * inlining asset bytes. Legacy inline entries pass through untouched.
 *
 * `dataUrlFor` fetches an attachment of the drawing's note: a cached fetch,
 * or the assets table each time, which is what a one-shot export wants.
 */
export async function inlineStoredFiles(
  stored: Record<string, PersistedFileRef | BinaryFileData>,
  dataUrlFor: (assetId: string) => Promise<string | null>
): Promise<BinaryFiles> {
  const files: BinaryFiles = {};
  await Promise.all(
    Object.entries(stored).map(async ([fileId, value]) => {
      if (isLegacyInlineFile(value)) {
        files[fileId] = value;
        return;
      }
      if (!isPersistedFileRef(value)) return;
      const dataURL = await dataUrlFor(value.assetId);
      if (!dataURL) return;
      files[fileId] = {
        id: fileId as BinaryFileData['id'],
        dataURL: dataURL as DataURL,
        mimeType: value.mimeType as BinaryFileData['mimeType'],
        created: value.created,
        version: value.version
      };
    })
  );
  return files;
}

export interface ExcalidrawFileStoreOptions {
  noteId: string;
  /** Called when an upload completes and a new reference is available. */
  onRefsChanged?: () => void;
  /** Gets every upload as it starts. The promise resolves once the reference
   *  has been handed on, or the upload has failed. It rejects only if the
   *  drawing has closed, for nothing tries again then. */
  onUpload?: (landed: Promise<void>) => void;
  /** Called when an image that only this window has could not be stored. */
  onFailed?: () => void;
  /** Whether the drawing shows the image. One that was deleted again needs no
   *  storing. */
  isShown?: (fileId: string) => boolean;
  /** Takes the reference of an upload that lands after `destroy`. */
  storeLate?: (fileId: string, ref: PersistedFileRef) => Promise<void>;
}

export class ExcalidrawFileStore {
  /** fileId → reference, for files whose bytes are in the assets table. */
  private readonly refs = new Map<string, PersistedFileRef>();
  /** By fileId what is in flight, so onChange storms don't re-upload. */
  private readonly uploading = new Map<string, Promise<void>>();
  /** Uploads that failed while the drawing was open. */
  private readonly failed = new Map<
    string,
    { file: BinaryFileData; error: unknown }
  >();
  /** Images an old version stored in the document itself. They are safe. */
  private readonly inline = new Set<string>();
  /** assetId → dataURL, so re-resolving a scene doesn't refetch bytes. */
  private readonly dataUrls = new Map<string, string>();
  private destroyed = false;

  constructor(private readonly opts: ExcalidrawFileStoreOptions) {}

  destroy(): void {
    this.destroyed = true;
    for (const [fileId, { file }] of this.shownFailures())
      void this.start(fileId, file);
    for (const landed of this.uploading.values())
      trackLateWrite(this.opts.noteId, landed);
  }

  /** Seed from what the Y.Doc already holds, so we don't re-upload. */
  adopt(refs: Record<string, PersistedFileRef>): void {
    for (const [fileId, ref] of Object.entries(refs)) {
      this.refs.set(fileId, ref);
      this.failed.delete(fileId);
    }
  }

  /** Whether the file is stored, on its way, or waits for another try. */
  has(fileId: string): boolean {
    return [this.refs, this.uploading, this.failed].some((files) =>
      files.has(fileId)
    );
  }

  /** References for the files a scene currently uses, skipping any whose
   *  upload hasn't landed yet. */
  refsFor(fileIds: Iterable<string>): Record<string, PersistedFileRef> {
    const out: Record<string, PersistedFileRef> = {};
    for (const fileId of fileIds) {
      const ref = this.refs.get(fileId);
      if (ref) out[fileId] = ref;
    }
    return out;
  }

  /** True once every file in the scene has a reference. */
  hasAllRefs(files: BinaryFiles): boolean {
    return Object.keys(files).every((fileId) => this.refs.has(fileId));
  }

  /**
   * Upload any file we don't have a reference for. Fire-and-forget: callers
   * get told via `onRefsChanged`. One that failed waits for `storeFailed`.
   */
  ensureUploaded(files: BinaryFiles): void {
    if (this.destroyed) return;
    for (const [fileId, file] of Object.entries(files)) {
      if (this.refs.has(fileId) || this.failed.has(fileId)) continue;
      if (!file?.dataURL || this.uploading.has(fileId)) continue;
      void this.start(fileId, file);
    }
  }

  /** Try the images that could not be stored again. Throws if one of them
   *  still cannot be. */
  async storeFailed(): Promise<void> {
    const again = this.shownFailures();
    await Promise.allSettled(
      again.map(([fileId, { file }]) => this.start(fileId, file))
    );
    // Once the drawing has closed, the upload reports its failure itself.
    if (this.destroyed) return;
    for (const [fileId] of again) {
      const failure = this.failed.get(fileId);
      if (failure) throw new ImageNotStored(failure.error);
    }
  }

  /** Resolves once the uploads on their way are over, failed ones too. */
  async uploadsOver(): Promise<void> {
    await Promise.allSettled(this.uploading.values());
  }

  private shownFailures() {
    return [...this.failed].filter(
      ([fileId]) => this.opts.isShown?.(fileId) ?? true
    );
  }

  /** Store the file. After `destroy` its reference goes to `storeLate`. */
  start(fileId: string, file: BinaryFileData): Promise<void> {
    const running = this.uploading.get(fileId);
    if (running) return running;
    const landed = this.upload(fileId, file).finally(() =>
      this.uploading.delete(fileId)
    );
    this.uploading.set(fileId, landed);
    this.opts.onUpload?.(landed);
    return landed;
  }

  private async upload(fileId: string, file: BinaryFileData): Promise<void> {
    const decoded = dataUrlToBytes(file.dataURL);
    if (!decoded) {
      console.warn(
        '[freeform] file %s is not a base64 data URL — not persisting',
        fileId
      );
      return;
    }
    const { noteId, storeLate, onRefsChanged } = this.opts;
    const store = async () => {
      const asset = await uploadDrawingAsset({
        owning_note_id: currentNoteId(noteId),
        mime_type: file.mimeType || decoded.mimeType,
        file: new Blob([decoded.bytes])
      });
      const ref: PersistedFileRef = {
        assetId: asset.id,
        mimeType: asset.mime_type,
        created: file.created ?? Date.now(),
        version: file.version
      };
      if (this.destroyed) return storeLate?.(fileId, ref);
      this.refs.set(fileId, ref);
      this.dataUrls.set(asset.id, file.dataURL);
      onRefsChanged?.();
    };
    try {
      await store();
      this.failed.delete(fileId);
    } catch (err) {
      console.warn('[freeform] failed to store image %s:', fileId, err);
      if (this.inline.has(fileId)) return;
      if (this.destroyed) {
        void reportClosedUnsaved(noteId, new ImageNotStored(err), () =>
          store().catch((error: unknown) => {
            throw new ImageNotStored(error);
          })
        );
        throw err;
      }
      const known = this.failed.has(fileId);
      this.failed.set(fileId, { file, error: err });
      if (!known) this.opts.onFailed?.();
    }
  }

  /**
   * Resolve for the live editor: cached fetches, plus migration of any
   * legacy inline entry into the assets table on first sight.
   */
  async resolve(
    stored: Record<string, PersistedFileRef | BinaryFileData>
  ): Promise<BinaryFiles> {
    const files = await inlineStoredFiles(stored, (assetId) =>
      this.dataUrlFor(assetId)
    );

    const legacy: BinaryFiles = {};
    for (const [fileId, value] of Object.entries(stored)) {
      if (isLegacyInlineFile(value)) legacy[fileId] = value;
    }
    for (const fileId of Object.keys(legacy)) this.inline.add(fileId);
    if (Object.keys(legacy).length > 0) this.ensureUploaded(legacy);
    return files;
  }

  private async dataUrlFor(assetId: string): Promise<string | null> {
    const cached = this.dataUrls.get(assetId);
    if (cached) return cached;
    try {
      const asset = await fetchDrawingAsset(this.opts.noteId, assetId);
      const dataURL = bytesToDataUrl(asset.bytes, asset.mime_type);
      this.dataUrls.set(assetId, dataURL);
      return dataURL;
    } catch (err) {
      // A reference whose asset hasn't synced to this device yet. The image
      // renders as missing until sync catches up, which is the same
      // behaviour markdown image assets have.
      console.warn('[freeform] image asset %s unavailable:', assetId, err);
      return null;
    }
  }
}
