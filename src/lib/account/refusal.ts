/**
 * What to tell the user when the sync server says no.
 *
 * The Rust side hands over the server's reason as a fixed word, see
 * `refusal` in src-tauri/src/auth/account.rs. The ones a person can act on
 * get a sentence of their own here, in the app's language. Anything else
 * falls back to the message that came with the error, which is the server's
 * own English.
 */

import { CommandErrorCode } from '$lib/api/core';
import { isCommandError, toErrorMessage } from '$lib/api/errors';
import { pushToast } from '$lib/components/toast.svelte';
import { tUi, tUiFormat, type UiKey } from '$lib/settings/i18n.svelte';
import { MOVE_REFUSAL_KEYS } from '$lib/stores/move-rules';
import { shortName } from '$lib/utils';

/** Reasons with a translated sentence. The key is the reason itself, the
 *  value the `ui` entry that holds the sentence. */
const SENTENCES: Record<string, UiKey> = {
  totp_required: 'account.refusal.codeRequired',
  totp_invalid: 'account.refusal.codeInvalid',
  totp_throttled: 'account.refusal.codeThrottled',
  totp_not_enabled: 'account.refusal.noAuthenticator',
  totp_not_started: 'account.refusal.setupNotStarted',
  throttled: 'account.refusal.throttled',
  login_bad_signature: 'account.refusal.wrongPassword',
  recovery_bad_signature: 'account.refusal.wrongRecoveryKey',
  recovery_key_malformed: 'account.refusal.notARecoveryKey',
  recovery_expired: 'account.refusal.recoveryExpired',
  recovery_used: 'account.refusal.recoveryUsed',
  user_not_found: 'account.refusal.unknownUser',
  user_exists: 'account.refusal.userExists',
  user_inactive: 'account.refusal.userDisabled',
  signup_closed: 'account.refusal.signupClosed',
  signup_invitation_invalid: 'account.refusal.signupCodeInvalid',
  authentication_failed: 'account.refusal.sessionEnded',
  not_signed_in: 'account.refusal.sessionEnded',
  unreachable: 'account.refusal.unreachable',
  server_failed: 'account.refusal.serverFailed',
  not_a_mindstream_server: 'account.refusal.notAServer',
  not_a_server_address: 'account.server.invalidUrl',
  server_protocol_too_new: 'account.refusal.serverTooNew',
  server_protocol_too_old: 'account.refusal.serverTooOld',
  link_invalid: 'account.refusal.linkInvalid',
  link_used: 'account.refusal.linkUsed',
  link_expired: 'account.refusal.linkExpired',
  link_other_server: 'account.refusal.linkOtherServer',
  already_member: 'account.refusal.alreadyMember',
  too_many_links: 'account.refusal.tooManyLinks',
  key_changed: 'account.refusal.keyChanged',
  inside_shared_folder: 'account.refusal.insideSharedFolder',
  // Limits of the plan that pays for a space. A sync that runs into one
  // has its own notice, see notifications/sync-status.ts. These are for
  // the dialogs: sharing a folder, inviting someone, accepting, joining.
  space_limit: 'account.refusal.spaceLimit',
  member_limit: 'account.refusal.memberLimit',
  storage_full: 'account.refusal.storageFull',
  item_too_large: 'account.refusal.itemTooLarge',
  // Not a plan's: the server's own limit on a body, or a proxy's.
  too_large_for_server: 'account.refusal.tooLargeForServer',
  plan_lapsed: 'account.refusal.planLapsed',
  // A move the store turns down, see move_rules.rs.
  ...MOVE_REFUSAL_KEYS
};

const WRONG_SIGN_IN = 'account.refusal.wrongSignIn';

/** The server wants a code from the authenticator before it goes on. */
export const REASON_CODE_REQUIRED = 'totp_required';
/** The code sent was wrong or already used. */
export const REASON_CODE_INVALID = 'totp_invalid';

/** The reason the server gave, or null for any other kind of failure. */
export function refusalReason(err: unknown): string | null {
  if (!isCommandError(err) || err.code !== CommandErrorCode.Refused) {
    return null;
  }
  return typeof err.reason === 'string' ? err.reason : null;
}

/** The translated sentence for a reason this app knows, or null. */
export function knownRefusal(err: unknown): string | null {
  const reason = refusalReason(err);
  const key = reason === null ? undefined : SENTENCES[reason];
  return key === undefined ? null : tUi(key);
}

/** A sentence for whatever went wrong, translated where the reason is one
 *  this app knows. */
export function describeRefusal(err: unknown): string {
  return knownRefusal(err) ?? toErrorMessage(err);
}

/** The same for signing in. The server answers a wrong password and a name
 *  without an account alike, so the sentence has to cover both. */
export function describeSignInRefusal(err: unknown): string {
  return refusalReason(err) === 'login_bad_signature'
    ? tUi(WRONG_SIGN_IN)
    : describeRefusal(err);
}

/** Say that creating, renaming or converting the item `name` failed, and why. */
export function nameFailure(
  key:
    | 'fileTree.createFailed'
    | 'fileTree.renameFailed'
    | 'fileTree.favouriteFailed'
    | 'fileTree.convertFailed',
  name: string,
  err: unknown
): string {
  return tUiFormat(key, {
    name: shortName(name),
    error: describeRefusal(err)
  });
}

/** The same as an error toast. */
export function toastNameFailure(...args: Parameters<typeof nameFailure>) {
  pushToast(nameFailure(...args), { variant: 'error' });
}

/** Show a refusal as an error toast. Anything else is thrown on. */
export function toastRefusal(err: unknown): void {
  if (refusalReason(err) === null) throw err;
  pushToast(describeRefusal(err), { variant: 'error' });
}
