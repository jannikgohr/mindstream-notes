import { expect, test, type Page } from '@playwright/test';
import { boot, treeItem } from './editor-helpers';
import { clickFileTreeCreateAction } from './file-tree-toolbar';

/** Paste a blue picture, larger than Excalidraw keeps them. */
function pastePicture(page: Page) {
  return page.locator('.excalidraw').evaluate(async (canvas: HTMLElement) => {
    canvas.focus();
    const picture = document.createElement('canvas');
    picture.width = 3000;
    picture.height = 1500;
    const context = picture.getContext('2d')!;
    context.fillStyle = '#0000ff';
    context.fillRect(0, 0, 3000, 1500);
    const blob = await new Promise<Blob>((resolve) =>
      picture.toBlob((png) => resolve(png!), 'image/png')
    );
    const clipboardData = new DataTransfer();
    clipboardData.items.add(new File([blob], 'a.png', { type: 'image/png' }));
    document.dispatchEvent(
      new ClipboardEvent('paste', { clipboardData, bubbles: true })
    );
  });
}

/** The size of what is blue on the canvas, in CSS pixels. */
function blueArea(page: Page) {
  return page.locator('canvas.static').evaluate((canvas: HTMLCanvasElement) => {
    const { width, height } = canvas;
    const { data } = canvas.getContext('2d')!.getImageData(0, 0, width, height);
    const columns = new Set<number>();
    const rows = new Set<number>();
    for (let i = 0; i < data.length; i += 4) {
      if (data[i] > 50 || data[i + 2] < 200 || data[i + 3] < 200) continue;
      columns.add((i / 4) % width);
      rows.add(Math.floor(i / 4 / width));
    }
    return { width: columns.size, height: rows.size };
  });
}

test('a picture stays when its drawing closes before Excalidraw has read it', async ({
  page
}) => {
  await boot(page);
  await clickFileTreeCreateAction(page, 'New drawing canvas');
  const draft = page.getByRole('textbox', { name: 'New drawing canvas' });
  await draft.fill('Sketch');
  await draft.press('Enter');
  await expect(page.locator('canvas.interactive')).toBeVisible();
  const box = (await page.locator('canvas.interactive').boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);

  // Excalidraw makes the id of a picture from its hash, before all else.
  await page.evaluate(() => {
    crypto.subtle.digest = () => new Promise(() => {});
  });
  await pastePicture(page);
  await page.getByRole('button', { name: 'Close Sketch', exact: true }).click();
  await expect(page.locator('canvas.interactive')).toHaveCount(0);
  await treeItem(page, 'Sketch').click();

  await expect
    .poll(async () => {
      const { width, height } = await blueArea(page);
      return height > 200 && Math.round((width / height) * 10) / 10;
    })
    .toBe(2);
});
