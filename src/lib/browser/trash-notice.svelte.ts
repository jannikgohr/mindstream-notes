import {
  readAppStorage,
  removeAppStorage,
  writeAppStorage
} from '$lib/storage/app-storage';
import { browserStorageEnabled } from './commands';
import { browserTabVaultId } from './vaults';

/**
 * The web app kept old trash until 0.5.2, whatever the setting said, so it
 * purges a vault only after its user has agreed. Finding nothing to purge is no
 * answer: sync can bring in old trash later.
 */
export const trashNotice = $state<{ days: number | null }>({ days: null });

const agreedKey = () =>
  `notes-app:trash-notice:v1:vault:${browserTabVaultId()}`;
const agreed = () => readAppStorage(agreedKey()) === '1';
let latest = 0;

/** Whether a sweep of trash older than `days` may run now. */
export async function mayPurgeTrash(days: number): Promise<boolean> {
  const check = ++latest;
  if (!browserStorageEnabled()) return false;
  if (agreed()) {
    trashNotice.days = null;
    return true;
  }
  if (days === 0) {
    trashNotice.days = null;
    return false;
  }
  const { invokeBrowser } = await import('./vault');
  const { notes, folders } = (await invokeBrowser('trash_counts', {
    olderThanDays: days
  })) as { notes: number; folders: number };
  // The setting changed or the notice was dismissed in the meantime.
  if (check !== latest || agreed()) return false;
  trashNotice.days = notes + folders > 0 ? days : null;
  return false;
}

/** Lets the next sweep purge. None runs now. */
export function dismissTrashNotice(): void {
  writeAppStorage(agreedKey(), '1');
  trashNotice.days = null;
}

/** The user agreed about the trash they had. Call this before a sign-in or a
 *  backup can bring in other trash, which may be older. */
export function forgetTrashAgreement(): void {
  removeAppStorage(agreedKey());
}
