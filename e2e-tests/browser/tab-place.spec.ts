import { expect, test, type Page } from '@playwright/test';
import { boot, createRootNote, dropOnGroup, treeItem } from './editor-helpers';
import { clickFileTreeCreateAction } from './file-tree-toolbar';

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

test('an ink note comes back at its place and zoom after it was unloaded', async ({
  page
}) => {
  const title = 'Untitled handwritten note';
  await clickFileTreeCreateAction(page, 'New handwritten note');
  await page
    .getByRole('textbox', { name: 'New handwritten note', exact: true })
    .press('Enter');
  await tab(page, title).dblclick();
  const canvas = page.getByLabel('Handwritten note canvas', { exact: true });
  const zoomLabel = page.getByRole('button', { name: 'Choose zoom' });
  await page.getByRole('button', { name: 'Zoom in' }).click();
  const zoom = (await zoomLabel.textContent())!;
  const box = (await canvas.boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.wheel(0, 1500);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width / 2 + 90, box.y + 150, { steps: 8 });
  await page.mouse.up();
  // An editor that still saves is not unloaded.
  await expect(page.getByLabel('Saved', { exact: true })).toBeVisible();
  /** The edges of the ink on the canvas. */
  const ink = () =>
    canvas.evaluate((el: HTMLCanvasElement) => {
      const { data } = el
        .getContext('2d')!
        .getImageData(0, 0, el.width, el.height);
      const xs: number[] = [];
      const ys: number[] = [];
      for (let i = 0; i < data.length; i += 4) {
        if (Math.max(data[i], data[i + 1], data[i + 2]) > 100) continue;
        xs.push((i / 4) % el.width);
        ys.push(Math.floor(i / 4 / el.width));
      }
      return [xs, ys].map((at) =>
        at.reduce(([a, b], n) => [Math.min(a, n), Math.max(b, n)], [1e9, -1])
      );
    });
  // Off the canvas, which marks the pointer on it.
  await treeItem(page, 'Ideas').hover();
  const before = await ink();
  expect(before[0][1]).toBeGreaterThan(before[0][0] + 80);
  const unloaded = await canvas.elementHandle();

  // The third tab opened after it unloads the editor.
  for (const note of ['Ideas', 'Sprint planning', 'Welcome']) {
    await treeItem(page, note).dblclick();
    await expect(canvas).toHaveCount(0);
    await expect(page.locator('.ProseMirror:visible')).toBeVisible();
  }
  await expect
    .poll(() => unloaded!.evaluate((el: HTMLCanvasElement) => el.width))
    .toBe(0);
  await tab(page, title).click();
  await expect(zoomLabel).toHaveText(zoom);
  await expect.poll(ink).toEqual(before);
});
