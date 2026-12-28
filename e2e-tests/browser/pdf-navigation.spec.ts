import { expect, test, type Page } from '@playwright/test';
import { PDFDocument, StandardFonts } from 'pdf-lib';
import { boot } from './editor-helpers';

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

/** Resolves once the page is drawn, and so has its real size. */
async function expectAtTop(page: Page, number: number) {
  await expect(
    pageHost(page, number).locator('.pdf-page-buffer-active canvas').first()
  ).toBeVisible();
  await expect.poll(() => pageTop(page, number)).toBe(16);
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
