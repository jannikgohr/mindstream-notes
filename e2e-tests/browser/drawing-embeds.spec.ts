/**
 * Web embeds in a drawing. A drawing loads them only from known sites and
 * sites the user allowed, whether it is shared or not. The rest, and http
 * pages, show a placeholder.
 */
import { expect, test, type Locator, type Page } from '@playwright/test';
import { boot } from './editor-helpers';
import { clickFileTreeCreateAction } from './file-tree-toolbar';

/** The canvas of a new drawing, with the pointer over it. */
async function newDrawing(page: Page, title: string) {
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
  return canvas;
}

function pasteText(canvas: Locator, text: string) {
  return canvas.evaluate((element, text) => {
    (element as HTMLElement).focus();
    const data = new DataTransfer();
    data.setData('text/plain', text);
    document.dispatchEvent(
      new ClipboardEvent('paste', { clipboardData: data, bubbles: true })
    );
  }, text);
}

/** The canvas of a new drawing with an embed of `link` on it. */
async function drawEmbed(page: Page, title: string, link: string) {
  const canvas = await newDrawing(page, title);
  await pasteText(canvas, link);
  return canvas;
}

/** A frame that brings its page along instead of a link. */
const FRAME_WITH_PAGE = {
  id: 'frame',
  type: 'iframe',
  x: 0,
  y: 0,
  width: 400,
  height: 300,
  customData: {
    generationData: { status: 'done', html: '<p>Brought along</p>' }
  }
};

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

test('a pasted frame does not load the page it brings along', async ({
  page
}) => {
  await boot(page);
  const canvas = await newDrawing(page, 'Frames');
  await pasteText(
    canvas,
    JSON.stringify({
      type: 'excalidraw/clipboard',
      elements: [FRAME_WITH_PAGE]
    })
  );
  const frame = canvas.locator('iframe').contentFrame().locator('body');
  await expect(frame).toContainText('No generation data');
});

test('a frame dropped from a library does not load it either', async ({
  page
}) => {
  await boot(page);
  const canvas = await newDrawing(page, 'Frames');
  await canvas.locator('canvas.interactive').evaluate(
    (element, library) => {
      const { x, y, width, height } = element.getBoundingClientRect();
      const data = new DataTransfer();
      data.setData('application/vnd.excalidrawlib+json', library);
      element.dispatchEvent(
        new DragEvent('drop', {
          dataTransfer: data,
          bubbles: true,
          cancelable: true,
          clientX: x + width / 2,
          clientY: y + height / 2
        })
      );
    },
    JSON.stringify({
      type: 'excalidrawlib',
      version: 2,
      libraryItems: [
        { id: 'item', status: 'unpublished', elements: [FRAME_WITH_PAGE] }
      ]
    })
  );
  const frame = canvas.locator('iframe').contentFrame().locator('body');
  await expect(frame).toContainText('No generation data');
});
