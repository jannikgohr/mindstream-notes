/**
 * Reusable signature library — backed by the synced Rust store.
 *
 * Signatures are reusable across PDF notes (draw once, re-apply to anything
 * you sign) and sync across the user's devices via Etebase, alongside
 * notes/folders/assets (see src-tauri/src/signatures + sync/mod.rs).
 *
 * On the wire a signature is a `SignatureRecord` whose `data` is the opaque
 * JSON geometry (`PdfSignatureSnapshot` minus its `id`); this module maps
 * between that and the `PdfSignatureSnapshot` the UI works with.
 */

import {
  listSignatures,
  saveSignature as apiSaveSignature,
  deleteSignature as apiDeleteSignature
} from '$lib/api/signatures';
import type { PdfSignatureSnapshot } from './types';
import { recordToSnapshot, snapshotToData } from './signature-codec';

/** The synced library as UI snapshots. */
export async function loadReusableSignatures(): Promise<
  PdfSignatureSnapshot[]
> {
  const records = await listSignatures();
  return records
    .map(recordToSnapshot)
    .filter((s): s is PdfSignatureSnapshot => s !== null);
}

export async function saveReusableSignature(
  sig: PdfSignatureSnapshot
): Promise<void> {
  await apiSaveSignature({ id: sig.id, data: snapshotToData(sig) });
}

export async function deleteReusableSignature(id: string): Promise<void> {
  await apiDeleteSignature(id);
}
