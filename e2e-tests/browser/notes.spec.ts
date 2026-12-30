import { expect, test } from '@playwright/test';
import { clickFileTreeCreateAction } from './file-tree-toolbar';
import { openDetailsPanel } from './details-panel';

/**
 * Create + select flows against the live tree store. Each test names its
 * note uniquely so parallel workers (each with a fresh page + fresh
 * in-memory store) never collide.
 */

test.beforeEach(async ({ page }) => {
  await page.goto('/');
  await expect(
    page.getByRole('button', { name: 'Welcome', exact: true })
  ).toBeVisible();
});

test('creates a new note from the toolbar', async ({ page }) => {
  const title = `Note ${Date.now()}`;

  await clickFileTreeCreateAction(page, 'New note');

  // The draft row focuses an inline rename input pre-filled "Untitled".
  const draft = page.getByRole('textbox', { name: 'New note' });
  await expect(draft).toBeFocused();
  await draft.fill(title);
  await draft.press('Enter');

  // The committed note shows up in the tree.
  await expect(
    page.getByRole('button', { name: title, exact: true })
  ).toBeVisible();

  // Enter leads on into the text.
  const text = page
    .getByRole('tabpanel', { name: title })
    .locator('.ProseMirror');
  await expect(text).toBeFocused();
  await page.keyboard.type('First words');
  await expect(text).toContainText('First words');
});

test('puts the cursor into a note made without asking for a name', async ({
  page
}) => {
  await page.keyboard.press('ControlOrMeta+p');
  const search = page.getByRole('dialog').getByRole('textbox');
  await expect(search).toBeFocused();
  await search.fill('New Markdown note');
  await search.press('Enter');
  const text = page
    .getByRole('tabpanel', { name: 'Untitled' })
    .locator('.ProseMirror');
  await expect(text).toBeFocused();
  await page.keyboard.type('First words');
  await expect(text).toContainText('First words');
});

test('leaves the cursor where it went while a new note opens', async ({
  page
}) => {
  await clickFileTreeCreateAction(page, 'New note');
  const draft = page.getByRole('textbox', { name: 'New note' });
  await draft.fill('Slow note');
  const elsewhere = page.getByRole('button', { name: 'Welcome', exact: true });
  // In one step, so the note cannot open in between.
  await draft.evaluate(
    (field, button) => {
      field.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })
      );
      (button as HTMLElement).focus();
    },
    await elsewhere.elementHandle()
  );

  await expect(
    page.getByRole('tabpanel', { name: 'Slow note' }).locator('.ProseMirror')
  ).toBeVisible();
  await expect(elsewhere).toBeFocused();
});

test('creates a new folder from the toolbar', async ({ page }) => {
  const name = `Folder ${Date.now()}`;

  await clickFileTreeCreateAction(page, 'New folder');
  const draft = page.getByRole('textbox', { name: 'New folder', exact: true });
  await expect(draft).toBeFocused();
  await draft.fill(name);
  await draft.press('Enter');

  await expect(page.getByRole('button', { name, exact: true })).toBeVisible();
});

test('selects a seeded note and shows its metadata', async ({ page }) => {
  await page.getByRole('button', { name: 'Personal', exact: true }).click();
  await page.getByRole('button', { name: 'Ideas', exact: true }).click();
  await openDetailsPanel(page);

  // The right-hand metadata panel reflects the selected note.
  await expect(page.getByText('Markdown note')).toBeVisible();
  await expect(page.getByText(/^\d+ words?( · \d+ min read)?$/)).toBeVisible();
});

test('switches between desktop note sources', async ({ page }) => {
  await page.getByRole('button', { name: 'Trash', exact: true }).click();
  await expect(page.getByText('Trash is empty.')).toBeVisible();

  await page.getByRole('button', { name: 'Favourites', exact: true }).click();
  await expect(
    page.getByText('Point at a note and click its star')
  ).toBeVisible();
});
