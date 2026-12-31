import type { StorageError } from './protocol';

const VALID_ROOM_UID = /^[A-Za-z0-9_-]{1,64}$/;

/**
 * Remote commands that always require a signed-in account in `browser-wasm/src/remote.rs`.
 * When the worker is still on the slim `storage` engine (`!syncEngineLoaded`), no session
 * is active, so answering here avoids downloading and compiling the ~4.8 MiB `storage-sync`
 * Wasm module just to return `not_signed_in`.
 */
const SIGNED_IN_ONLY_COMMANDS = new Set([
  'sync',
  'list_incoming_shares',
  'accept_share',
  'decline_share',
  'leave_shared_collection',
  'stop_sharing_synced',
  'list_collection_members',
  'set_collection_member_access',
  'remove_collection_member',
  'invite_collection',
  'create_share_link',
  'list_share_links',
  'revoke_share_link',
  'user_key_info',
  'own_key_fingerprint'
]);

export type SignedOutRemoteOutcome =
  | { handled: false }
  | { handled: true; ok: true; result: null }
  | { handled: true; ok: false; error: StorageError };

export function signedOutRemoteOutcome(
  command: string,
  args?: Record<string, unknown>
): SignedOutRemoteOutcome {
  if (
    command === 'session' ||
    command === 'note_room_info' ||
    command === 'take_lost_folders'
  ) {
    return { handled: true, ok: true, result: null };
  }
  if (command === 'note_room_ticket') {
    const collection = args?.collection;
    const item = args?.item;
    if (
      typeof collection !== 'string' ||
      typeof item !== 'string' ||
      !VALID_ROOM_UID.test(collection) ||
      !VALID_ROOM_UID.test(item)
    ) {
      return {
        handled: true,
        ok: false,
        error: { code: 'invalidArgument', message: 'malformed room' }
      };
    }
    return { handled: true, ok: true, result: null };
  }
  if (SIGNED_IN_ONLY_COMMANDS.has(command)) {
    return {
      handled: true,
      ok: false,
      error: {
        code: 'refused',
        reason: 'not_signed_in',
        message: 'not signed in'
      }
    };
  }
  return { handled: false };
}
