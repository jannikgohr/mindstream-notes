import { toErrorMessage } from '$lib/api/errors';
import { tUi } from '$lib/settings/i18n.svelte';

/** Another tab or window owns the vault. The message is the whole sentence
 *  to show, not a cause to wrap in "… failed: {error}." */
export class OpenElsewhereError extends Error {
  override name = 'OpenElsewhereError';
}

/** The browser refused the new tab a vault was to open in. */
export class NewTabBlockedError extends Error {
  override name = 'NewTabBlockedError';
}

/** `key`'s message around the error, or the refusal on its own. */
export function vaultFailureText(
  err: unknown,
  key: Parameters<typeof tUi>[0]
): string {
  return err instanceof OpenElsewhereError
    ? err.message
    : tUi(key).replace('{error}', () => toErrorMessage(err));
}
