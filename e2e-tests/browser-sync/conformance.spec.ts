/**
 * The browser and the native app sync the same account through a real
 * server, which hosts the browser app as a deployed one does. Both run the
 * same Rust engine: the app's blocking build, and the browser's Wasm build
 * whose requests go through `fetch`. What one writes, the other reads:
 * the Etebase ciphertext, the MessagePack payloads and the notes' Yjs state.
 */
import { expect, test } from '@playwright/test';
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

test('old trash that sync brings to a browser vault stays until its user agrees', async ({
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
  const settings = await signIn(page, native.username);
  await syncNow(settings, /Notes pulled: 1/);
  expect(await trashedTitles(page)).toEqual(['Trashed long ago']);

  await page.clock.install();
  // Blocked service workers register as undefined, which the app's hourly
  // update check trips over once the clock jumps.
  await page.addInitScript(() => {
    navigator.serviceWorker.register = () => new Promise(() => {});
  });
  await page.reload();
  await openApp(page);
  const notice = page.getByRole('alert').filter({ hasText: 'for good after' });
  await expect(notice).toBeVisible();
  const asked = await watchVault(page, 'trash_counts');
  await page.clock.fastForward('01:00:01');
  await asked();
  expect(await trashedTitles(page)).toEqual(['Trashed long ago']);
  await expect(notice).toBeVisible();
});
