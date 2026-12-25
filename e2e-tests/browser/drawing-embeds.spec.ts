/**
 * Web embeds in a drawing. A drawing loads them only from known sites and
 * sites the user allowed, whether it is shared or not. The rest, and http
 * pages, show a placeholder.
 */
import { expect, test, type Page } from '@playwright/test';
import { boot } from './editor-helpers';
import { clickFileTreeCreateAction } from './file-tree-toolbar';

/** The canvas of a new drawing with an embed of `link` on it. */
async function drawEmbed(page: Page, title: string, link: string) {
  await clickFileTreeCreateAction(page, 'New drawing canvas');
  const draft = page.getByRole('textbox', { name: 'New drawing canvas' });
  await draft.fill(title);
  await draft.press('Enter');
  const canvas = page.locator('.freeform-canvas-host:visible .excalidraw');
  // The drawing open before may still be in view.
  await expect(canvas.locator('.excalidraw__embeddable-container')).toHaveCount(
    0
  );
  await expect(canvas).toBeVisible();

  const box = (await canvas.boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await canvas.evaluate((element, text) => {
    (element as HTMLElement).focus();
    const data = new DataTransfer();
    data.setData('text/plain', text);
    document.dispatchEvent(
      new ClipboardEvent('paste', { clipboardData: data, bubbles: true })
    );
  }, link);
  return canvas;
}

test('an own drawing asks once for a site, and the next one does not', async ({
  page
}) => {
  const link = 'https://embed.invalid/page';
  await page
    .context()
    .route(link, (route) => route.fulfill({ body: 'embedded' }));
  await boot(page);

  const first = await drawEmbed(page, 'First', link);
  const allow = first.getByRole('button', { name: 'Allow embed.invalid' });
  await expect(allow).toBeVisible();
  await expect(first.locator('iframe')).toHaveCount(0);
  await page.keyboard.press('Shift+Digit1');
  await allow.click();
  await expect(first.locator('iframe')).toHaveAttribute('src', link);

  const second = await drawEmbed(page, 'Second', link);
  await expect(second.locator('iframe')).toHaveAttribute('src', link);
  await expect(second.locator('.freeform-embed-placeholder')).toHaveCount(0);
});

test('a button of an embed placeholder works on the first click', async ({
  page
}) => {
  await page
    .context()
    .route('http://embed.invalid/**', (route) =>
      route.fulfill({ body: 'opened' })
    );
  await boot(page);
  const canvas = await drawEmbed(page, 'Embeds', 'http://embed.invalid/page');
  const button = canvas.getByRole('button', { name: 'Open in browser' });
  await expect(button).toBeVisible();
  await page.keyboard.press('Shift+Digit1');

  // Not Playwright's click, which would wait until the button takes one.
  const at = (await button.boundingBox())!;
  const popup = page.waitForEvent('popup', { timeout: 5_000 });
  await page.mouse.move(at.x + at.width / 2, at.y + at.height / 2, {
    steps: 5
  });
  await page.mouse.down();
  await page.mouse.up();
  expect((await popup).url()).toBe('http://embed.invalid/page');

  // A drawing tool goes over the placeholder, not into its button.
  await page.keyboard.press('r');
  await expect(button).toHaveCSS('pointer-events', 'none');
});
