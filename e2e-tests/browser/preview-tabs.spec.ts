import { expect, test, type Page } from '@playwright/test';
import { boot, createRootNote, treeItem } from './editor-helpers';

const tabs = (page: Page) => page.locator('.dv-tabs-container > .dv-tab');
const tab = (page: Page, title: string) =>
  tabs(page).filter({ hasText: title });
const previewTab = (page: Page, title: string) =>
  tab(page, title).locator('.preview-tab');

test.beforeEach(async ({ page }) => {
  await boot(page);
  await treeItem(page, 'Personal').click();
  await treeItem(page, 'Work').click();
});

test('a click opens a preview tab that the next click replaces', async ({
  page
}) => {
  const before = await tabs(page).count();
  await treeItem(page, 'Ideas').click();
  await expect(previewTab(page, 'Ideas')).toHaveCount(1);

  await treeItem(page, 'Sprint planning').click();
  await expect(tab(page, 'Ideas')).toHaveCount(0);
  await expect(previewTab(page, 'Sprint planning')).toHaveCount(1);
  await expect(tabs(page)).toHaveCount(before + 1);
});

test('double-clicking a note in the tree keeps its tab', async ({ page }) => {
  await treeItem(page, 'Ideas').dblclick();
  await expect(tab(page, 'Ideas')).toHaveCount(1);
  await expect(previewTab(page, 'Ideas')).toHaveCount(0);

  await treeItem(page, 'Sprint planning').click();
  await expect(tab(page, 'Ideas')).toHaveCount(1);
});

test('double-clicking a preview tab keeps it', async ({ page }) => {
  await treeItem(page, 'Ideas').click();
  await expect(previewTab(page, 'Ideas')).toHaveCount(1);
  await tab(page, 'Ideas').dblclick();
  await expect(previewTab(page, 'Ideas')).toHaveCount(0);

  await treeItem(page, 'Sprint planning').click();
  await expect(tab(page, 'Ideas')).toHaveCount(1);
});

test('editing a preview note keeps its tab', async ({ page }) => {
  await treeItem(page, 'Ideas').click();
  await expect(previewTab(page, 'Ideas')).toHaveCount(1);
  const editor = page.locator('.ProseMirror:visible');
  await editor.click();
  await page.keyboard.type(' kept');
  await expect(previewTab(page, 'Ideas')).toHaveCount(0);

  await treeItem(page, 'Sprint planning').click();
  await expect(tab(page, 'Ideas')).toHaveCount(1);
});

test('a group moved into another keeps the preview tab it brings', async ({
  page
}) => {
  await createRootNote(page, 'Fourth');
  await tab(page, 'Fourth').click({ button: 'middle' });
  await expect(tab(page, 'Fourth')).toHaveCount(0);

  await treeItem(page, 'Ideas').click();
  await expect(previewTab(page, 'Ideas')).toHaveCount(1);
  await treeItem(page, 'Sprint planning').click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Open to the right' }).click();
  await expect(tab(page, 'Sprint planning')).toHaveCount(1);
  await treeItem(page, 'Fourth').click();
  await expect(previewTab(page, 'Fourth')).toHaveCount(1);
  const groups = page.locator('.dv-groupview');
  await expect(groups).toHaveCount(2);

  const from = (await groups
    .nth(1)
    .locator('.dv-void-container')
    .boundingBox())!;
  const to = (await groups.nth(0).boundingBox())!;
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  await page.mouse.move(to.x + to.width / 2, to.y + to.height / 2, {
    steps: 20
  });
  await page.mouse.up();

  await expect(groups).toHaveCount(1);
  await expect(previewTab(page, 'Ideas')).toHaveCount(1);
  await expect(previewTab(page, 'Fourth')).toHaveCount(0);
  await expect(tab(page, 'Fourth')).toHaveCount(1);
});
