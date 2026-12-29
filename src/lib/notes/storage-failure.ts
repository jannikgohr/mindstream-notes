import { CommandErrorCode } from '$lib/api/core';
import { isCommandError, toErrorMessage } from '$lib/api/errors';
import { tUi } from '$lib/settings/i18n.svelte';

const FULL = /disk is full|no space left|quota|os error (28|112)\b/i;
const REFUSED =
  /readonly database|read-only file system|permission denied|access is denied|unable to open database|os error (5|13|30)\b/i;

/**
 * Why this device could not store or read its notes, or null when the
 * failure is not one of its storage. SQLite and the system only say it in
 * prose, and an error can lose its code on the way here.
 */
export function describeStorageFailure(err: unknown): string | null {
  const message = toErrorMessage(err);
  if (FULL.test(message)) return tUi('storage.failure.full');
  if (REFUSED.test(message)) return tUi('storage.failure.refused');
  const ofStorage =
    (isCommandError(err) &&
      (err.code === CommandErrorCode.Database ||
        err.code === CommandErrorCode.Io)) ||
    /^(database|io) error\b|^storage request timed out/i.test(message);
  return ofStorage ? tUi('storage.failure.other') : null;
}
