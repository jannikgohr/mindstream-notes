/**
 * What becomes of changes that were never synced once an account is out of a
 * shared folder: on the device that leaves it, and on its others.
 */
import { expect, test, type Page } from '@playwright/test';
import {
  fileTree,
  NativeDevice,
  newUsername,
  observeStorage,
  openAccount,
  openApp,
  savedBody,
  showTreeSource,
  signIn,
  syncNow,
  trashedTitles
} from './helpers';

const COPY = 'Plan (unsynced, from Team)';

/** Sign in, open the shared note and write at its `place`, without a sync
 *  after. The pages edit the note live, so two that write at the same place
 *  can put their words inside each other's. */
async function writeInSharedNote(
  page: Page,
  username: string,
  place: 'Home' | 'End',
  text: string
) {
  await observeStorage(page);
  await openApp(page);
  const settings = await signIn(page, username);
  await syncNow(settings, /Notes pulled: [1-9]/);
  await page.keyboard.press('Escape');
  await showTreeSource(page, 'Shared');
  await fileTree(page)
    .getByRole('button', { name: 'Team', exact: true })
    .click();
  await fileTree(page)
    .getByRole('button', { name: 'Plan', exact: true })
    .click();
  const editor = page.locator('.ProseMirror').first();
  await expect(editor).toContainText('Written by the owner.');
  await editor.press(place);
  await editor.pressSequentially(text);
}

async function leaveTeam(page: Page) {
  await fileTree(page)
    .getByRole('button', { name: 'Team', exact: true })
    .click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Leave shared folder…' }).click();
  await page.getByRole('button', { name: 'Leave', exact: true }).click();
}

test('leaving asks about unsynced changes, and the other device keeps its own in the trash', async ({
  browser,
  page: leaving,
  baseURL
}) => {
  // It takes over a minute and a half in Firefox, and CI can be slower.
  test.setTimeout(240_000);
  const server = `${baseURL}/`;
  const owner = new NativeDevice(server, newUsername('owner'));
  const member = new NativeDevice(server, newUsername('member'));
  owner.signup();
  member.signup();
  owner.folder('Team');
  owner.note('Plan', 'Written by the owner.', 'Team');
  owner.sync();
  owner.share('Team', member.username);
  owner.sync();
  member.accept();

  const other = await (await browser.newContext()).newPage();
  await writeInSharedNote(
    other,
    member.username,
    'Home',
    'From the other device. '
  );
  await writeInSharedNote(leaving, member.username, 'End', ' From here.');

  // The server takes no notes for now.
  await leaving.route(/\/item\/(transaction|batch)\//, (route) =>
    route.fulfill({ status: 503 })
  );
  await leaveTeam(leaving);
  const question = leaving.getByText(
    /^1 note in “Team” has changes that aren't synced\./
  );
  await expect(question).toBeVisible({ timeout: 60_000 });
  await leaving.getByRole('button', { name: 'Cancel', exact: true }).click();
  await expect(question).toBeHidden();
  expect(await savedBody(leaving, 'Plan')).toContain('From here.');

  await leaveTeam(leaving);
  await leaving
    .getByRole('button', { name: 'Leave and discard', exact: true })
    .click({ timeout: 60_000 });
  await expect(
    fileTree(leaving).getByRole('button', { name: 'Team', exact: true })
  ).toHaveCount(0);
  await expect(leaving.getByLabel('Close Plan')).toHaveCount(0);
  expect(await trashedTitles(leaving)).toEqual([]);

  await syncNow(await openAccount(other), /Notes pushed/);
  await other.keyboard.press('Escape');
  await expect.poll(() => trashedTitles(other)).toEqual([COPY]);
  await other
    .getByRole('button', { name: 'Open notifications', exact: true })
    .click();
  await expect(
    other.getByText(
      '1 note from “Team” had unsynced changes. It is in the trash.'
    )
  ).toBeVisible();

  owner.sync();
  const plan = owner.dump().notes.find((note) => note.title === 'Plan');
  expect(plan?.body).toBe('Written by the owner.');
});
