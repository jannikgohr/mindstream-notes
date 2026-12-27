import { expect, test, type Page } from '@playwright/test';
import { boot, fileTree, treeItem } from './editor-helpers';

/**
 * A file tree longer than its pane. Only the rows around the view are on the
 * page, so what acts on a row further away has to bring it back first. The
 * component tests in row-window.svelte.test.ts cover which rows are drawn;
 * these need real scrolling, focus and drags.
 */

const NOTES = 80;
const name = (i: number) => `Row ${String(i).padStart(2, '0')}`;

/** Fills Personal by dropping PDFs on it. The last one opens. */
async function addToPersonal(page: Page, titles: string[]) {
  const dataTransfer = await page.evaluateHandle((titles) => {
    const transfer = new DataTransfer();
    for (const title of titles) {
      transfer.items.add(
        new File(['%PDF-1.4'], `${title}.pdf`, { type: 'application/pdf' })
      );
    }
    return transfer;
  }, titles);
  await treeItem(page, 'Personal').dispatchEvent('dragover', { dataTransfer });
  await treeItem(page, 'Personal').dispatchEvent('drop', { dataTransfer });
  await expect(
    page.getByRole('tab', { name: titles.at(-1) }).first()
  ).toBeVisible();
}

const scrollTree = (page: Page, top: number) =>
  fileTree(page).evaluate((el, top) => el.scrollTo(0, top), top);

test.use({ viewport: { width: 1280, height: 700 } });

test.beforeEach(async ({ page }) => {
  await boot(page);
  await addToPersonal(
    page,
    Array.from({ length: NOTES }, (_, i) => name(i))
  );
  await scrollTree(page, 0);
  await expect(treeItem(page, name(0))).toBeInViewport();
  await expect(treeItem(page, name(50))).toHaveCount(0);
});

test('locates an open note that is far out of view', async ({ page }) => {
  await scrollTree(page, 50 * 28);
  await treeItem(page, name(50)).click();
  await scrollTree(page, 0);
  // The clicked row stays on the page, out of view.
  await expect(treeItem(page, name(50))).not.toBeInViewport();

  await treeItem(page, 'Personal').click();
  await expect(treeItem(page, name(50))).toHaveCount(0);
  await page.getByRole('button', { name: 'Locate the open note' }).click();
  await expect(treeItem(page, name(50))).toBeInViewport({ ratio: 1 });
});

test('Tab, F2 and Delete go on from a row that scrolled out', async ({
  page
}) => {
  await treeItem(page, name(5)).click({ modifiers: ['ControlOrMeta'] });
  await treeItem(page, name(5)).focus();
  await scrollTree(page, 60 * 28);
  await expect(treeItem(page, name(60))).toBeInViewport();
  await expect(treeItem(page, name(5))).toBeFocused();

  await page.keyboard.press('F2');
  const input = fileTree(page).getByRole('textbox');
  await expect(input).toBeFocused();
  await input.fill('Row 05 renamed');
  await scrollTree(page, 60 * 28);
  await expect(input).toHaveValue('Row 05 renamed');
  await input.press('Enter');
  await scrollTree(page, 0);
  await expect(treeItem(page, 'Row 05 renamed')).toBeInViewport();

  await treeItem(page, name(4)).focus();
  await scrollTree(page, 60 * 28);
  await page.keyboard.press('Shift+Tab');
  await expect(treeItem(page, name(3))).toBeFocused();
  await expect(treeItem(page, name(3))).toBeInViewport();

  await treeItem(page, name(7)).click();
  await treeItem(page, name(7)).focus();
  await scrollTree(page, 60 * 28);
  await page.keyboard.press('Delete');
  await expect(
    page
      .getByRole('status')
      .filter({ hasText: `"${name(7)}" moved to the trash` })
  ).toBeVisible();
});

test('drags a note to a folder that was not drawn when the drag began', async ({
  page
}) => {
  await expect(treeItem(page, 'Work')).not.toBeInViewport();
  const tree = (await fileTree(page).boundingBox())!;
  await treeItem(page, name(1)).hover();
  await page.mouse.down();
  await page.mouse.move(tree.x + 80, tree.y + tree.height / 2, { steps: 4 });
  // Rows 0 and 79 are always there; the one dragged has to stay.
  await scrollTree(page, NOTES * 28);
  await expect(treeItem(page, name(75))).toBeInViewport();
  await expect(treeItem(page, name(1))).toHaveCount(1);

  const work = (await treeItem(page, 'Work').boundingBox())!;
  await page.mouse.move(work.x + 60, work.y + work.height / 2, { steps: 4 });
  // The synthetic drag reports the row under the pointer at the next move.
  await page.mouse.move(work.x + 62, work.y + work.height / 2);
  // The folder under the pointer opens and its rows move down.
  await expect(treeItem(page, 'Work')).toHaveAttribute('aria-expanded', 'true');
  await page.mouse.up();

  await expect(
    fileTree(page)
      .getByRole('button', { name: 'Work', exact: true })
      .locator('xpath=following-sibling::div[1]')
      .getByRole('button', { name: name(1), exact: true })
  ).toHaveCount(1);
  await expect(treeItem(page, name(1))).toHaveCount(1);
});

test('notes added above the view leave the rows in it where they are', async ({
  page
}) => {
  await scrollTree(page, 40 * 28 + 10);
  const row = treeItem(page, name(43));
  await expect(row).toBeInViewport();
  const before = (await row.boundingBox())!.y;
  await addToPersonal(
    page,
    Array.from({ length: 30 }, (_, i) => `Above ${i + 10}`)
  );
  await expect(row).toBeInViewport();
  expect((await row.boundingBox())!.y).toBeCloseTo(before, 0);
});
