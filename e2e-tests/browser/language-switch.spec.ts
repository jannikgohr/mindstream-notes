/** What is open already follows a change of the app's language. */
import { expect, test, type Page } from '@playwright/test';
import { clickFileTreeCreateAction } from './file-tree-toolbar';
import { boot, createRootNote } from './editor-helpers';

/** As another tab of the app does when the language is changed there. */
const switchToGerman = (page: Page) =>
  page.evaluate(() => {
    const key = 'notes-app:language';
    localStorage.setItem(key, 'de');
    window.dispatchEvent(
      new StorageEvent('storage', {
        key,
        newValue: 'de',
        storageArea: localStorage
      })
    );
  });

test('an open note and its tab change language with the app', async ({
  page
}) => {
  await boot(page);
  await createRootNote(page, 'Sketch');
  const editor = page.locator('.ProseMirror:visible');
  await editor.click();
  const hint = editor.locator('.crepe-placeholder');
  await expect(hint).toHaveAttribute('data-placeholder', 'Start writing…');
  await expect(page.getByLabel('Close Sketch')).toBeVisible();

  await switchToGerman(page);
  await expect(page.getByLabel('Sketch schließen')).toBeVisible();
  await expect(hint).toHaveAttribute('data-placeholder', 'Schreib los …');
});

test('an open board names new cards in the language chosen since', async ({
  page
}) => {
  await boot(page);
  await clickFileTreeCreateAction(page, 'New Kanban board');
  const draft = page.getByRole('textbox', { name: 'New note' });
  await draft.fill('Sprint');
  await draft.press('Enter');
  await expect(
    page.getByRole('toolbar', { name: 'Kanban board toolbar' })
  ).toBeVisible();

  await switchToGerman(page);
  await page.getByRole('button', { name: 'Karte hinzufügen' }).first().click();
  await expect(page.locator('.wx-card').first()).toContainText('Neue Karte');
});

test('a note opened before the texts of the language arrive gets them too', async ({
  page
}) => {
  let deliver = () => {};
  const delivered = new Promise<void>((resolve) => (deliver = resolve));
  await page.route('**/_app/immutable/chunks/*.js', async (route) => {
    const response = await route.fetch();
    const body = await response.text();
    if (body.includes('Schreib los')) await delivered;
    await route.fulfill({ response, body });
  });
  await page.addInitScript(() =>
    localStorage.setItem('notes-app:language', 'de')
  );
  await boot(page);
  await createRootNote(page, 'Sketch');
  const editor = page.locator('.ProseMirror:visible');
  await editor.click();
  const hint = editor.locator('.crepe-placeholder');
  await expect(hint).toHaveAttribute('data-placeholder', 'Start writing…');
  await expect(page.getByLabel('Close Sketch')).toBeVisible();

  deliver();
  await expect(hint).toHaveAttribute('data-placeholder', 'Schreib los …');
  await expect(page.getByLabel('Sketch schließen')).toBeVisible();
});
