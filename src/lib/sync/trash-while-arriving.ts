import type { TreeItemRef } from '$lib/components/file-explorer-helpers';
import { alert } from '$lib/components/confirm-dialog.svelte';
import { tUi } from '$lib/settings/i18n.svelte';
import { pullProgress } from './pull-progress.svelte';

/**
 * Whether `items`, or everything in the trash, can't be deleted for good yet,
 * which the user is told. A note that arrives after its folder was deleted
 * would land at the top level, on every device.
 */
export async function refusedWhileArriving(
  items?: TreeItemRef[] | null
): Promise<boolean> {
  if (!pullProgress.arriving) return false;
  if (items && !items.some((item) => item.kind === 'folder')) return false;
  await alert({
    title: tUi('sync.arriving.title'),
    message: tUi('sync.arriving.trash')
  });
  return true;
}
