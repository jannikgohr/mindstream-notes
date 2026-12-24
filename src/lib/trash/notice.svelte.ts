import { trashCounts } from '$lib/api/data';
import { browserStorageEnabled } from '$lib/browser/commands';
import { browserTabVaultId } from '$lib/browser/vaults';
import {
  readAppStorage,
  removeAppStorage,
  writeAppStorage
} from '$lib/storage/app-storage';

/**
 * Asks before old trash goes for the first time, where nobody chose how long
 * to keep it. An account is asked once, and the answer is its value from then
 * on. The web app kept old trash until 0.5.2, whatever the setting said, so
 * signed out it asks too, once per vault. Finding nothing to purge is no
 * answer: sync can bring in old trash later.
 */
export const trashNotice = $state<{ days: number | null; account: boolean }>({
  days: null,
  account: false
});

/** The vault holds an account's data and has no session, so nothing goes. */
export const trashPaused = $state({ on: false });

const agreedKey = () =>
  `notes-app:trash-notice:v1:vault:${browserTabVaultId()}`;
const agreed = () => readAppStorage(agreedKey()) === '1';
let latest = 0;

/** Asks if the trash holds anything older than `days`. */
async function ask(days: number, account: boolean): Promise<void> {
  const check = ++latest;
  if (days === 0) {
    trashNotice.days = null;
    return;
  }
  const { notes, folders } = await trashCounts(days);
  // The setting changed or the notice was answered in the meantime.
  if (check !== latest) return;
  trashNotice.days = notes + folders > 0 ? days : null;
  trashNotice.account = account;
}

/** For an account without a value, whose answer `days` would become. */
export const askForAccount = (days: number) => ask(days, true);

/** Whether a signed-out sweep of trash older than `days` may run now. */
export async function mayPurgeTrash(days: number): Promise<boolean> {
  if (!browserStorageEnabled()) return false;
  if (agreed()) {
    closeTrashNotice();
    return true;
  }
  await ask(days, false);
  return false;
}

export function closeTrashNotice(): void {
  latest++;
  trashNotice.days = null;
}

/** Lets the next signed-out sweep purge. None runs now. */
export function agreeToPurge(): void {
  writeAppStorage(agreedKey(), '1');
  closeTrashNotice();
}

/** The user agreed about the trash they had. Call this before a sign-in or a
 *  backup can bring in other trash, which may be older. */
export function forgetTrashAgreement(): void {
  removeAppStorage(agreedKey());
}
