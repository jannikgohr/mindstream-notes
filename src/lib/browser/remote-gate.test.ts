import { describe, expect, it } from 'vitest';
import { signedOutRemoteOutcome } from './remote-gate';

describe('signedOutRemoteOutcome', () => {
  it('answers session and room info with null without loading sync Wasm', () => {
    expect(signedOutRemoteOutcome('session')).toEqual({
      handled: true,
      ok: true,
      result: null
    });
    expect(signedOutRemoteOutcome('take_lost_folders')).toEqual({
      handled: true,
      ok: true,
      result: null
    });
    expect(signedOutRemoteOutcome('note_room_info', { id: 'n1' })).toEqual({
      handled: true,
      ok: true,
      result: null
    });
  });

  it('validates room uids on note_room_ticket before returning null', () => {
    expect(
      signedOutRemoteOutcome('note_room_ticket', {
        collection: 'col_123',
        item: 'item-456'
      })
    ).toEqual({ handled: true, ok: true, result: null });

    expect(
      signedOutRemoteOutcome('note_room_ticket', {
        collection: 'bad/uid',
        item: 'item-456'
      })
    ).toEqual({
      handled: true,
      ok: false,
      error: { code: 'invalidArgument', message: 'malformed room' }
    });
  });

  it('refuses sync and sharing mutations with not_signed_in', () => {
    for (const command of [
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
    ]) {
      expect(signedOutRemoteOutcome(command)).toEqual({
        handled: true,
        ok: false,
        error: {
          code: 'refused',
          reason: 'not_signed_in',
          message: 'not signed in'
        }
      });
    }
  });

  it('delegates auth and public share commands to the sync engine', () => {
    for (const command of [
      'server_info',
      'login',
      'signup',
      'recover',
      'restore',
      'get_collection_share_state',
      'open_share_link',
      'claim_share_link'
    ]) {
      expect(signedOutRemoteOutcome(command)).toEqual({ handled: false });
    }
  });
});
