import { expect, test, type Page } from '@playwright/test';
import { PDFDocument, StandardFonts } from 'pdf-lib';
import { boot, dropOnGroup, treeItem } from './editor-helpers';

// A Letter cover, then sizes that differ from it both ways.
const SIZES: [number, number][] = [
  [595, 842],
  [842, 595],
  [612, 1008],
  [595, 842],
  [420, 595]
];
const PAGES = 60;

async function openMixedPdf(page: Page) {
  const pdf = await PDFDocument.create();
  const font = await pdf.embedFont(StandardFonts.Helvetica);
  for (let i = 1; i <= PAGES; i += 1) {
    const sheet = pdf.addPage(i === 1 ? [612, 792] : SIZES[i % SIZES.length]);
    sheet.drawText(`Page ${i}`, { x: 50, y: 400, font });
    if (i % 25 === 0) sheet.drawText('needle', { x: 50, y: 30, font });
  }
  const dataTransfer = await page.evaluateHandle(
    (bytes) => {
      const data = new DataTransfer();
      data.items.add(
        new File([new Uint8Array(bytes)], 'Mixed sizes.pdf', {
          type: 'application/pdf'
        })
      );
      return data;
    },
    Array.from(await pdf.save())
  );
  const banner = page.getByRole('banner');
  await banner.dispatchEvent('dragover', { dataTransfer });
  await banner.dispatchEvent('drop', { dataTransfer });
  await expect(pageHost(page, 1).locator('canvas').first()).toBeVisible();
}

const pageHost = (page: Page, number: number) =>
  page.locator(`figure[data-page-number="${number}"] .pdf-page-host`);

/** Pixels between the top of the scroller and the top of a page. */
const pageTop = (page: Page, number: number) =>
  pageHost(page, number).evaluate((host) =>
    Math.round(
      host.getBoundingClientRect().top -
        host.closest('.pdf-page-scroller')!.getBoundingClientRect().top
    )
  );

/** The page under the middle of the view, and how far down it in percent. */
const middle = (page: Page) =>
  page.locator('.pdf-page-scroller').evaluate((scroller) => {
    const view = scroller.getBoundingClientRect();
    const y = view.top + scroller.clientHeight / 2;
    for (const host of scroller.querySelectorAll('.pdf-page-host')) {
      const rect = host.getBoundingClientRect();
      if (rect.bottom >= y)
        return {
          page: host.closest('figure')!.dataset.pageNumber,
          percent: Math.round(((y - rect.top) / rect.height) * 100)
        };
    }
    return null;
  });

/** Resolves once the page is drawn, and so has its real size. */
async function expectAtTop(page: Page, number: number) {
  await expect(
    pageHost(page, number).locator('.pdf-page-buffer-active canvas').first()
  ).toBeVisible();
  await expect.poll(() => pageTop(page, number)).toBe(16);
}

/** Resolves once these pages have their own sizes instead of the cover's. */
async function expectMeasured(page: Page, first: number, last: number) {
  for (let number = first; number <= last; number += 1) {
    const [width, height] = SIZES[number % SIZES.length];
    await expect
      .poll(() =>
        pageHost(page, number).evaluate((host) => {
          const rect = host.getBoundingClientRect();
          return rect.width / rect.height;
        })
      )
      .toBeCloseTo(width / height, 2);
  }
}

test.beforeEach(async ({ page }) => {
  await boot(page);
  await openMixedPdf(page);
});

test('the page field and the page buttons land on their page', async ({
  page
}) => {
  const field = page.getByRole('textbox', { name: 'Page number' });
  for (const number of [41, 14]) {
    await field.fill(String(number));
    await field.press('Enter');
    await expectAtTop(page, number);
    await expect(field).toHaveValue(String(number));
  }
  const previous = page.getByRole('button', { name: 'Previous page' });
  await previous.click();
  await expectAtTop(page, 13);

  // At 50% the last two pages are both in full view at the end.
  await page.getByRole('button', { name: 'Choose zoom' }).click();
  await page.getByRole('menuitem', { name: '50%', exact: true }).click();
  await field.fill(String(PAGES));
  await field.press('Enter');
  await expect(pageHost(page, PAGES)).toBeInViewport({ ratio: 1 });
  await expect(field).toHaveValue(String(PAGES));
  await previous.click();
  await expect(field).toHaveValue(String(PAGES - 1));
  await previous.click();
  await expect(field).toHaveValue(String(PAGES - 2));
});

test('zooming and fit width keep the middle of the view', async ({ page }) => {
  const field = page.getByRole('textbox', { name: 'Page number' });
  await field.fill('41');
  await field.press('Enter');
  await expectAtTop(page, 41);
  const before = await middle(page);

  const zoomLabel = page.getByRole('button', { name: 'Choose zoom' });
  await page.getByRole('button', { name: 'Zoom in' }).click();
  await expect(zoomLabel).toHaveText('120%');
  await expect.poll(() => middle(page)).toEqual(before);

  await zoomLabel.click();
  await page.getByRole('menuitem', { name: '200%' }).click();
  await expect(zoomLabel).toHaveText('200%');
  await expect.poll(() => middle(page)).toEqual(before);

  await zoomLabel.click();
  await page.getByRole('menuitem', { name: 'Fit width' }).click();
  await expect(zoomLabel).not.toHaveText('200%');
  await expect.poll(() => middle(page)).toEqual(before);

  await page.getByRole('button', { name: 'Toggle comments' }).click();
  await expect(
    page.getByRole('complementary', { name: 'PDF comments' })
  ).toBeVisible();
  await expect.poll(() => middle(page)).toEqual(before);
});

test('a tab comes back at its place and zoom', async ({ page }) => {
  const tab = page
    .locator('.dv-tabs-container > .dv-tab')
    .filter({ hasText: 'Mixed sizes' });
  const scroller = page.locator('.pdf-page-scroller');
  await tab.dblclick();
  await treeItem(page, 'Personal').click();
  await treeItem(page, 'Work').click();
  const zoomLabel = page.getByRole('button', { name: 'Choose zoom' });
  await page.getByRole('button', { name: 'Zoom in' }).click();
  await expect(zoomLabel).toHaveText('120%');
  const field = page.getByRole('textbox', { name: 'Page number' });
  await field.fill('41');
  await field.press('Enter');
  await expectAtTop(page, 41);
  // A size that arrives above a view on the move moves what it shows.
  await expectMeasured(page, 26, 40);
  const top = await scroller.evaluate((el) => (el.scrollTop += 300));
  await expect.poll(() => scroller.evaluate((el) => el.scrollTop)).toBe(top);
  const before = await middle(page);

  await treeItem(page, 'Ideas').dblclick();
  await expect(scroller).toHaveCount(0);
  await page.setViewportSize({ width: 1000, height: 600 });
  await tab.click();
  await expect.poll(() => middle(page)).toEqual(before);

  // The third tab opened after it unloads the viewer.
  for (const note of ['Ideas', 'Sprint planning', 'Welcome']) {
    await treeItem(page, note).dblclick();
    await expect(scroller).toHaveCount(0);
    await expect(page.locator('.ProseMirror:visible')).toBeVisible();
  }
  await tab.click();
  await expect.poll(() => middle(page)).toEqual(before);
  await expect(zoomLabel).toHaveText('120%');
  await expect(field).toHaveValue('41');
});

test('a tab alone in its group keeps its place when it moves', async ({
  page
}) => {
  const groupWith = (title: string) =>
    page.locator('.dv-groupview').filter({
      has: page.locator('.dv-tab').filter({ hasText: title })
    });
  const pdfTab = page
    .locator('.dv-tabs-container > .dv-tab')
    .filter({ hasText: 'Mixed sizes' });
  await pdfTab.dblclick();
  await treeItem(page, 'Welcome').dblclick();
  await dropOnGroup(page, pdfTab, groupWith('Welcome'), 'right');
  await expect(page.locator('.dv-groupview')).toHaveCount(2);
  const field = page.getByRole('textbox', { name: 'Page number' });
  await field.fill('41');
  await field.press('Enter');
  await expectAtTop(page, 41);
  const before = await middle(page);

  await dropOnGroup(page, pdfTab, groupWith('Welcome'), 'left');
  await expect
    .poll(async () => {
      const pdf = await groupWith('Mixed sizes').boundingBox();
      const note = await groupWith('Welcome').boundingBox();
      return pdf!.x < note!.x;
    })
    .toBe(true);
  await expect.poll(() => middle(page)).toEqual(before);
  await expect(field).toHaveValue('41');
});

test('search goes to its hits and wraps', async ({ page }) => {
  await page.keyboard.press('ControlOrMeta+f');
  const find = page.getByRole('search');
  await find.getByRole('textbox').fill('needle');
  const next = find.getByRole('button', { name: 'Next match' });
  // The word is at the foot of the page, out of view when its top is in view.
  const activeHit = (number: number) =>
    pageHost(page, number).locator('.pdf-search-hit-active');
  await expect(activeHit(25)).toBeInViewport();
  await expect(find).toContainText('1 of 2');
  await next.click();
  await expect(activeHit(50)).toBeInViewport();
  await expect(find).toContainText('2 of 2');
  await next.click();
  await expect(activeHit(25)).toBeInViewport();
  await expect(find).toContainText('1 of 2');
});
