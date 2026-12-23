/**
 * Web embeds in a drawing. An http page never loads in one, so it shows the
 * placeholder that an unknown site gets in a shared drawing, without a share.
 */
import { expect, test } from '@playwright/test';
import { boot } from './editor-helpers';
import { clickFileTreeCreateAction } from './file-tree-toolbar';

test('a button of an embed placeholder works on the first click', async ({
  page
}) => {
  await page
    .context()
    .route('http://embed.invalid/**', (route) =>
      route.fulfill({ body: 'opened' })
    );
  await boot(page);
  await clickFileTreeCreateAction(page, 'New drawing canvas');
  const draft = page.getByRole('textbox', { name: 'New drawing canvas' });
  await draft.fill('Embeds');
  await draft.press('Enter');
  const canvas = page.locator('.freeform-canvas-host .excalidraw');
  await expect(canvas).toBeVisible();

  const box = (await canvas.boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await canvas.evaluate((element) => {
    (element as HTMLElement).focus();
    const data = new DataTransfer();
    data.setData('text/plain', 'http://embed.invalid/page');
    document.dispatchEvent(
      new ClipboardEvent('paste', { clipboardData: data, bubbles: true })
    );
  });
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
