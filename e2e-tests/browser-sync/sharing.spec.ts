/**
 * Sharing and live editing between the browser and the native engine, through
 * the server that hosts the browser app.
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
  versionsOf
} from './helpers';
import { openDetailsPanel } from '../browser/details-panel';

test('a folder the native app shares reaches the browser, and the browser edits it', async ({
  page,
  baseURL
}) => {
  const server = `${baseURL}/`;
  const owner = new NativeDevice(server, newUsername('owner'));
  const member = new NativeDevice(server, newUsername('member'));
  owner.signup();
  member.signup();
  owner.folder('Shared natively');
  owner.note('Shared note', 'Written by the owner', 'Shared natively');
  owner.sync();
  owner.share('Shared natively', member.username);
  owner.sync();

  await observeStorage(page);
  await openApp(page);
  const settings = await signIn(page, member.username);
  await syncNow(settings, /Notes pushed/);
  await page.keyboard.press('Escape');

  await page
    .getByRole('button', { name: 'Open notifications', exact: true })
    .click();
  await expect(
    page.getByText(`${owner.username} shared “Shared natively” with you`)
  ).toBeVisible();
  await page.getByRole('button', { name: 'Accept', exact: true }).click();
  // Accepting asks for the sync that brings the folder.
  await showTreeSource(page, 'Shared');
  await fileTree(page)
    .getByRole('button', { name: 'Shared natively', exact: true })
    .click({ timeout: 60_000 });
  await fileTree(page)
    .getByRole('button', { name: 'Shared note', exact: true })
    .click();
  const editor = page.locator('.ProseMirror').first();
  await expect(editor).toContainText('Written by the owner');

  await editor.press('End');
  await editor.pressSequentially(' and the browser');
  await expect
    .poll(() => savedBody(page, 'Shared note'))
    .toContain('and the browser');
  await syncNow(await openAccount(page), /Notes pushed: 1/);

  owner.sync();
  const note = owner.dump().notes.find((n) => n.title === 'Shared note');
  expect(note?.body).toContain('Written by the owner and the browser');
});

test('a folder the browser shares reaches the native app', async ({
  page,
  baseURL
}) => {
  const server = `${baseURL}/`;
  const owner = new NativeDevice(server, newUsername('bowner'));
  const member = new NativeDevice(server, newUsername('nmember'));
  owner.signup();
  member.signup();
  owner.folder('Shared from the browser');
  owner.note(
    'From the browser owner',
    'Shared body',
    'Shared from the browser'
  );
  owner.sync();

  await openApp(page);
  const settings = await signIn(page, owner.username);
  await syncNow(settings, /Notes pulled: 1, folders: 1/);
  await page.keyboard.press('Escape');

  await fileTree(page)
    .getByRole('button', { name: 'Shared from the browser', exact: true })
    .click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Sharing', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Share folder…' }).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByLabel('Users').fill(member.username);
  await dialog.getByRole('button', { name: 'Invite', exact: true }).click();
  await expect(page.getByText(`Invited ${member.username}`)).toBeVisible();
  await dialog.getByRole('button', { name: 'Close', exact: true }).click();
  // Sharing moved the folder into its own space. Its rows go up with a sync.
  await syncNow(await openAccount(page), /Notes pushed: 1, folders: 1/);

  member.accept();
  member.sync();
  const notes = member.dump().notes;
  expect(notes.find((n) => n.title === 'From the browser owner')?.body).toBe(
    'Shared body'
  );
});

test('an invite link opens in the web app the server hosts, and joins', async ({
  page,
  baseURL
}) => {
  const server = `${baseURL}/`;
  const owner = new NativeDevice(server, newUsername('linker'));
  const member = new NativeDevice(server, newUsername('joiner'));
  owner.signup();
  member.signup();
  owner.folder('Joined by link');
  owner.note('Behind the link', 'Linked body', 'Joined by link');
  owner.sync();
  const link = owner.link('Joined by link');
  owner.sync();

  await openApp(page);
  const settings = await signIn(page, member.username);
  await syncNow(settings, /Notes pushed/);
  await page.keyboard.press('Escape');

  // The server's page for the link hands it to the web app.
  await page.goto(link);
  await page
    .getByRole('link', { name: 'Open in the web app', exact: true })
    .click();
  const dialog = page.getByRole('dialog', { name: 'Join a shared folder' });
  await expect(dialog.getByLabel('Invite link')).toHaveValue(link);
  await expect(page).not.toHaveURL(/#join=/);
  await dialog.getByRole('button', { name: 'Continue', exact: true }).click();
  await expect(
    dialog.getByText(`${owner.username} invites you to “Joined by link”`)
  ).toBeVisible();
  await dialog.getByRole('button', { name: 'Join', exact: true }).click();
  await expect(page.getByText('Joined “Joined by link”')).toBeVisible();

  // Joining starts the sync that brings the folder in.
  await showTreeSource(page, 'Shared');
  await fileTree(page)
    .getByRole('button', { name: 'Joined by link', exact: true })
    .click({ timeout: 60_000 });
  await fileTree(page)
    .getByRole('button', { name: 'Behind the link', exact: true })
    .click();
  await expect(page.locator('.ProseMirror').first()).toContainText(
    'Linked body'
  );
});

test('two browsers edit one note live, through its room', async ({
  browser,
  baseURL
}) => {
  const native = new NativeDevice(`${baseURL}/`, newUsername('live'));
  native.signup();
  native.note('Edited live', 'Start.');
  native.sync();

  const pages: Page[] = [];
  let connect = () => {};
  const typed = new Promise<void>((resolve) => (connect = resolve));
  for (const _ of [1, 2]) {
    const page = await (await browser.newContext()).newPage();
    await page.route('**/room-ticket/', async (route) => {
      await typed;
      await route.continue();
    });
    await observeStorage(page);
    await openApp(page);
    const settings = await signIn(page, native.username);
    // The second also pulls the notes the first started with.
    await syncNow(settings, /Notes pulled: \d+/);
    await page.keyboard.press('Escape');
    await fileTree(page)
      .getByRole('button', { name: 'Edited live', exact: true })
      .click();
    const editor = page.locator('.ProseMirror').first();
    await expect(editor).toContainText('Start.');
    // The first writes before it has reached the room.
    if (pages.length === 0) {
      await editor.press('End');
      await editor.pressSequentially(' Typed in the first browser.');
      connect();
    }
    pages.push(page);
  }
  const [first, second] = pages;
  // Sync runs by hand only here, so this can only come through the room.
  await expect(second.locator('.ProseMirror').first()).toContainText(
    'Typed in the first browser.',
    { timeout: 30_000 }
  );

  // Going back asks first once the second knows that somebody else is here.
  await first.locator('.ProseMirror').first().press('Home');
  await expect(second.locator('.ProseMirror-yjs-cursor')).toBeAttached();

  // The second goes back to the version from before that. The first, which
  // has made no version since, keeps what it typed in its own history.
  await openDetailsPanel(second);
  await second.getByRole('button', { name: /Note created/ }).click();
  await second.getByRole('button', { name: 'Restore this version' }).click();
  await second.getByRole('button', { name: 'Restore', exact: true }).click();
  await expect(first.locator('.ProseMirror').first()).toHaveText('Start.');
  await expect
    .poll(() => versionsOf(first, 'Edited live'))
    .toContainEqual({
      origin: 'local',
      body: 'Start. Typed in the first browser.'
    });
});
