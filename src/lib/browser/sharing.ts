/**
 * The sharing commands in a browser, run by the storage worker against the
 * server that hosts the page. Without one there is nothing to share with, and
 * each command falls back as it does in the UI fixtures.
 */
import { toErrorMessage } from '$lib/api/errors';
import { syncNow } from '$lib/api/sync';
import { parseInviteLink, sameServer } from '$lib/sharing/invite-link';
import { hostingServer } from './server';
import { invokeRemote } from './vault';

export async function invokeSharing<T>(
  command: string,
  args: Record<string, unknown> | undefined,
  fallback: () => T | Promise<T>
): Promise<unknown> {
  const hosting = await hostingServer();
  if (!hosting) {
    // An empty answer would read as having left.
    if (command === 'leave_shared_collection')
      throw {
        code: 'refused',
        reason: 'unreachable',
        message: 'no server answers'
      };
    return fallback();
  }
  // The page talks to its own server alone, and a link's preview would ask
  // the link's server.
  const link =
    (command === 'open_share_link' || command === 'claim_share_link') &&
    typeof args?.link === 'string'
      ? parseInviteLink(args.link)
      : null;
  if (link && !sameServer(link.serverUrl, hosting.url))
    throw {
      code: 'refused',
      reason: 'link_other_server',
      message: `this link is for ${link.serverUrl}`
    };
  if (command === 'stop_sharing_collection') return stopSharing(args);
  return invokeRemote(command, args);
}

/**
 * Stop sharing a folder this account owns. What the members pushed has to be
 * here first, since deleting the collection deletes what was not pulled, and
 * the vault copies go up after, as the app's command does.
 */
async function stopSharing(args: Record<string, unknown> | undefined) {
  try {
    await syncNow();
  } catch (error) {
    throw new Error(`Sync before you stop sharing: ${toErrorMessage(error)}`, {
      cause: error
    });
  }
  await invokeRemote('stop_sharing_synced', args);
  await syncNow().catch((error: unknown) =>
    console.warn('[sharing] sync after stop sharing', error)
  );
  return null;
}
