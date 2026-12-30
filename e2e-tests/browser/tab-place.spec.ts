import { expect, test, type Page } from '@playwright/test';
import { boot, createRootNote, dropOnGroup, treeItem } from './editor-helpers';

const tab = (page: Page, title: string) =>
  page.locator('.dv-tabs-container > .dv-tab').filter({ hasText: title });
const groupOf = (page: Page, title: string) =>
  page.locator('.dv-groupview').filter({ has: tab(page, title) });

test.beforeEach(async ({ page }) => {
  await boot(page);
  await treeItem(page, 'Personal').click();
  await treeItem(page, 'Work').click();
});

test('a note keeps its place when its group or the one beside it moves', async ({
  page
}) => {
  await treeItem(page, 'Welcome').dblclick();
  await createRootNote(page, 'Long note');
  await treeItem(page, 'Long note').dblclick();
  const pane = page
    .locator('[data-note-scroll]:visible')
    .filter({ hasText: 'Line 60' });
  await page.locator('.ProseMirror:visible').click();
  await page.keyboard.insertText(
    Array.from({ length: 120 }, (_, i) => `Line ${i + 1}`).join('\n\n')
  );
  await dropOnGroup(
    page,
    tab(page, 'Long note'),
    groupOf(page, 'Welcome'),
    'right'
  );
  const groups = page.locator('.dv-groupview');
  await expect(groups).toHaveCount(2);

  /** The paragraph at the top of the pane. */
  const atTop = () =>
    pane.evaluate((el) => {
      const { top } = el.getBoundingClientRect();
      return [...el.querySelectorAll('.ProseMirror > p')].find(
        (p) => p.getBoundingClientRect().bottom > top
      )?.textContent;
    });
  await pane
    .getByText('Line 60', { exact: true })
    .evaluate((el) => el.scrollIntoView({ block: 'start' }));
  await expect.poll(atTop).toBe('Line 60');
  const left = async (title: string) =>
    (await groupOf(page, title).boundingBox())!.x;

  // Alone in its group.
  await dropOnGroup(
    page,
    tab(page, 'Long note'),
    groupOf(page, 'Welcome'),
    'left'
  );
  await expect
    .poll(async () => (await left('Long note')) < (await left('Welcome')))
    .toBe(true);
  await expect.poll(atTop).toBe('Line 60');

  // The group stays, but gets a neighbour below it.
  await treeItem(page, 'Ideas').click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Open to the right' }).click();
  await expect(groups).toHaveCount(3);
  await dropOnGroup(
    page,
    tab(page, 'Ideas'),
    groupOf(page, 'Long note'),
    'bottom'
  );
  await expect
    .poll(async () => (await left('Long note')) === (await left('Ideas')))
    .toBe(true);
  await expect.poll(atTop).toBe('Line 60');

  // With a second tab in its group, dragged by the tab bar.
  await tab(page, 'Long note').click();
  await treeItem(page, 'Sprint planning').dblclick();
  await expect(groups).toHaveCount(3);
  await tab(page, 'Long note').click();
  await expect.poll(atTop).toBe('Line 60');
  await dropOnGroup(
    page,
    groupOf(page, 'Long note').locator('.dv-void-container'),
    groupOf(page, 'Welcome'),
    'right'
  );
  await expect
    .poll(async () => (await left('Long note')) > (await left('Welcome')))
    .toBe(true);
  await expect.poll(atTop).toBe('Line 60');
});
