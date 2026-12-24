/**
 * The browser and the native app sync the same account through a real
 * server, which hosts the browser app as a deployed one does. Both run the
 * same Rust engine: the app's blocking build, and the browser's Wasm build
 * whose requests go through `fetch`. What one writes, the other reads:
 * the Etebase ciphertext, the MessagePack payloads and the notes' Yjs state.
 */
import { expect, test, type Page } from '@playwright/test';
import { clickFileTreeCreateAction } from '../browser/file-tree-toolbar';
import {
  fileTree,
  NativeDevice,
  newUsername,
  observeStorage,
  openAccount,
  openApp,
  savedBody,
  signIn,
  syncNow,
  trashedTitles,
  watchVault
} from './helpers';

test('what the native app writes, the browser reads, and the other way round', async ({
  page,
  baseURL
}) => {
  const native = new NativeDevice(`${baseURL}/`, newUsername('conform'));
  native.signup();
  native.folder('From native');
  native.note(
    'Written natively',
    'A body from the native engine',
    'From native',
    'native'
  );
  native.sync();

  await observeStorage(page);
  await openApp(page);
  const settings = await signIn(page, native.username);
  await syncNow(settings, /Notes pulled: 1, folders: 1/);
  await page.keyboard.press('Escape');

  await fileTree(page)
    .getByRole('button', { name: 'From native', exact: true })
    .click();
  await fileTree(page)
    .getByRole('button', { name: 'Written natively', exact: true })
    .click();
  await expect(page.locator('.ProseMirror').first()).toContainText(
    'A body from the native engine'
  );

  const title = 'Written in the browser';
  const body = 'A body from the browser engine';
  await clickFileTreeCreateAction(page, 'New note');
  const draft = page.getByRole('textbox', { name: 'New note', exact: true });
  await draft.fill(title);
  await draft.press('Enter');
  await fileTree(page)
    .getByRole('button', { name: title, exact: true })
    .click();
  await page.locator('.ProseMirror').first().fill(body);
  await expect.poll(() => savedBody(page, title)).toContain(body);
  const account = await openAccount(page);
  await syncNow(account, /Notes pushed: 1, folders: 0/);

  native.sync();
  const notes = native.dump().notes;
  expect(notes.find((note) => note.title === title)?.body).toContain(body);
  // The browser's first sync sent its own starting notes too.
  expect(notes.map((note) => note.title)).toEqual(
    expect.arrayContaining(['Welcome', 'Written natively', title])
  );
});

test('a remembered sign-in outlasts a reload, and one for this tab ends with it', async ({
  page,
  baseURL
}) => {
  const native = new NativeDevice(`${baseURL}/`, newUsername('remember'));
  native.signup();

  await openApp(page);
  const login = page.waitForRequest(/\/authentication\/login\/$/);
  await signIn(page, native.username);
  // Chromium keeps its own User-Agent, so the device list needs this one.
  expect((await login).headers()['mindstream-device']).toMatch(
    /^Mindstream Notes \((Chrome|Firefox), /
  );
  await page.reload();
  await openApp(page);
  let settings = await openAccount(page);
  await expect(settings.getByTestId('account-username')).toHaveText(
    native.username
  );

  await settings.getByRole('button', { name: 'Sign out' }).click();
  await expect(settings.getByTestId('account-form')).toBeVisible();
  await page.keyboard.press('Escape');
  await signIn(page, native.username, { remember: false });
  await page.reload();
  await openApp(page);
  settings = await openAccount(page);
  await expect(settings.getByTestId('account-form')).toBeVisible();
});

const trashNotice = (page: Page) =>
  page.getByRole('alert').filter({ hasText: 'Every signed-in device' });

/** Starts of the app from here on have a clock the test moves. */
async function installClock(page: Page) {
  await page.clock.install();
  // Blocked service workers register as undefined, which the app's hourly
  // update check trips over once the clock jumps.
  await page.addInitScript(() => {
    navigator.serviceWorker.register = () => new Promise(() => {});
  });
}

test('an account nobody chose a trash retention for asks before old trash goes', async ({
  page,
  baseURL
}) => {
  const native = new NativeDevice(`${baseURL}/`, newUsername('trash'));
  native.signup();
  native.note('Trashed long ago', 'Still wanted');
  native.trash('Trashed long ago', 40);
  native.sync();

  await observeStorage(page);
  await openApp(page);
  // An answer from before the sign-in was about other trash.
  await page.evaluate(() =>
    localStorage.setItem('notes-app:trash-notice:v1:vault:default', '1')
  );
  let settings = await signIn(page, native.username);
  await syncNow(settings, /Notes pulled: 1/);
  await page.keyboard.press('Escape');
  const notice = trashNotice(page);
  await expect(notice).toContainText('30 days');

  // The sync engine cannot be loaded, so the remembered session stays shut.
  // This tab is not signed out for that.
  await page.evaluate(() =>
    localStorage.setItem('notes-app:trash-notice:v1:vault:default', '1')
  );
  const blocked = '**/storage-sync*';
  await page.route(blocked, (route) => route.abort());
  const unread = page.waitForEvent('console', (message) =>
    message.text().includes('session refresh failed')
  );
  await page.reload();
  await openApp(page);
  await unread;
  expect(await trashedTitles(page)).toEqual(['Trashed long ago']);
  await page.unroute(blocked);

  await installClock(page);
  await page.reload();
  await openApp(page);
  // Only a sync can say that nobody answered elsewhere meanwhile.
  await expect(notice).toBeHidden();
  settings = await openAccount(page);
  await settings.getByRole('button', { name: 'Sync now' }).click();
  await page.keyboard.press('Escape');
  await expect(notice).toBeVisible();
  const asked = await watchVault(page, 'trash_counts');
  await page.clock.fastForward('01:00:01');
  await asked();
  expect(await trashedTitles(page)).toEqual(['Trashed long ago']);

  await notice.getByRole('button', { name: 'OK' }).click();
  await expect(notice).toBeHidden();
  settings = await openAccount(page);
  await settings.getByRole('button', { name: 'Sync now' }).click();
  await expect.poll(() => trashedTitles(page)).toEqual([]);
  await settings.getByRole('button', { name: 'Sync now' }).click();
  await expect.poll(() => (native.sync(), native.trashed())).toEqual([]);
});

test('a browser vault keeps trash as long as its account does', async ({
  page,
  baseURL
}) => {
  const native = new NativeDevice(`${baseURL}/`, newUsername('retention'));
  native.signup();
  native.note('Trashed long ago', 'Still wanted');
  native.trash('Trashed long ago', 40);
  native.keepTrash(0);
  native.sync();

  await observeStorage(page);
  await openApp(page);
  let settings = await signIn(page, native.username);
  await syncNow(settings, /Notes pulled: 1/);
  const retention = settings.getByRole('button', { name: 'Trash retention' });
  const openData = () =>
    settings.getByRole('button', { name: /^Data/ }).first().click();
  await openData();
  await expect(retention).toContainText('Forever');
  await expect(
    settings.getByText('Applies to your whole account.')
  ).toBeVisible();

  await installClock(page);
  await page.reload();
  await openApp(page);
  settings = await openAccount(page);
  await settings.getByRole('button', { name: 'Sync now' }).click();
  const settled = await watchVault(page, 'settle_trash_retention');
  await page.clock.fastForward('01:00:01');
  await settled();
  expect(await trashedTitles(page)).toEqual(['Trashed long ago']);
  await expect(trashNotice(page)).toBeHidden();

  await openData();
  await retention.click();
  const chosen = await watchVault(page, 'choose_trash_retention');
  await page.getByRole('option', { name: '30 days' }).click();
  await chosen();
  await settings
    .getByRole('button', { name: /^Account/ })
    .first()
    .click();
  await settings.getByRole('button', { name: 'Sync now' }).click();
  await expect.poll(() => trashedTitles(page)).toEqual([]);
  await settings.getByRole('button', { name: 'Sync now' }).click();
  await expect.poll(() => (native.sync(), native.trashed())).toEqual([]);
});

test('a signed-out browser vault keeps the trash of its account', async ({
  page,
  baseURL
}) => {
  const native = new NativeDevice(`${baseURL}/`, newUsername('signedout'));
  native.signup();
  native.note('Trashed long ago', 'Still wanted');
  native.trash('Trashed long ago', 40);
  native.keepTrash(0);
  native.sync();

  await observeStorage(page);
  await openApp(page);
  let settings = await signIn(page, native.username);
  await syncNow(settings, /Notes pulled: 1/);
  await settings.getByRole('button', { name: 'Sign out' }).click();
  await expect(settings.getByTestId('account-form')).toBeVisible();

  const retention = settings.getByRole('button', { name: 'Trash retention' });
  const openData = () =>
    settings.getByRole('button', { name: /^Data/ }).first().click();
  await openData();
  await expect(
    settings.getByText('Old trash stays until you sign in again.')
  ).toBeVisible();
  await expect(retention).toContainText('Forever');
  await retention.click();
  const heard = await watchVault(page, 'settle_trash_retention');
  await page.getByRole('option', { name: '30 days' }).click();
  await heard();
  // An answer about the trash of a vault without an account.
  await page.evaluate(() =>
    localStorage.setItem('notes-app:trash-notice:v1:vault:default', '1')
  );
  await page.reload();
  await openApp(page);
  settings = await openAccount(page);
  await openData();
  await expect(
    settings.getByText('Old trash stays until you sign in again.')
  ).toBeVisible();
  expect(await trashedTitles(page)).toEqual(['Trashed long ago']);
  await expect(trashNotice(page)).toBeHidden();

  await page.keyboard.press('Escape');
  settings = await signIn(page, native.username);
  await settings.getByRole('button', { name: 'Sync now' }).click();
  await openData();
  await expect(retention).toContainText('Forever');
  expect(await trashedTitles(page)).toEqual(['Trashed long ago']);
});
