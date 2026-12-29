/**
 * The sync problems that hold right now, for the marks that stay where a
 * problem is. A notice the user dismissed still counts.
 */
import { alert } from '$lib/components/confirm-dialog.svelte';
import type { AppNotification, NotificationKind } from './types';
import { notificationState } from './store.svelte';

const SYNC_PROBLEMS: ReadonlySet<NotificationKind> = new Set([
  'session-ended',
  'sync-failed',
  'sync-format',
  'sync-limit',
  'sync-offline',
  'sync-protocol'
]);

type SyncNotice = AppNotification<{ title: string; message: string }>;

export interface FolderProblem {
  folder_id: string;
  notification: SyncNotice;
}

function syncNotices(): SyncNotice[] {
  return notificationState.items.filter((item): item is SyncNotice =>
    SYNC_PROBLEMS.has(item.kind)
  );
}

/** What keeps a shared folder from syncing, one entry for each problem. */
export function folderProblems(): FolderProblem[] {
  return syncNotices().flatMap((notification) =>
    notification.folderId
      ? [{ folder_id: notification.folderId, notification }]
      : []
  );
}

export function folderProblemsLabel(
  problems: readonly FolderProblem[]
): string {
  return problems.map(({ notification }) => notification.data.title).join('\n');
}

export function explainFolderProblems(
  problems: readonly FolderProblem[]
): void {
  for (const { notification } of problems) void alert(notification.data);
}

/** What the account page lists: every problem that is not one folder's. */
export function accountProblems(): SyncNotice[] {
  return syncNotices().filter((item) => !item.folderId);
}

/** Whether the way to the account page is marked. Being offline is not worth
 *  it: it passes, and there is nothing to do there. */
export function accountNeedsAttention(): boolean {
  return accountProblems().some((item) => item.kind !== 'sync-offline');
}
