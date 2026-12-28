/**
 * What the user does in one drawing leaves the other open ones alone. They stay
 * mounted, also in a tab that is not in view.
 */
import { expect, test, type Locator, type Page } from '@playwright/test';
import { boot, treeItem } from './editor-helpers';
import { clickFileTreeCreateAction } from './file-tree-toolbar';

/** Opens the tab of the drawing and returns its canvas. */
async function show(page: Page, title: string): Promise<Locator> {
  await page.getByRole('tab', { name: title, exact: true }).click();
  const drawing = page.getByRole('tabpanel', { name: title, exact: true });
  await expect(drawing.locator('canvas.interactive')).toBeVisible();
  return drawing;
}

/** A click at a place in the drawing. */
async function press(page: Page, drawing: Locator, x: number, y: number) {
  const box = (await drawing.boundingBox())!;
  await page.mouse.click(box.x + x, box.y + y);
}

/** Drags the mouse, from and to places in the drawing. */
async function drag(
  page: Page,
  drawing: Locator,
  from: [number, number],
  to: [number, number]
) {
  const box = (await drawing.boundingBox())!;
  await page.mouse.move(box.x + from[0], box.y + from[1]);
  await page.mouse.down();
  await page.mouse.move(box.x + to[0], box.y + to[1], { steps: 5 });
  await page.mouse.up();
}

/** A new drawing, in a tab of its own, with a rectangle on it. */
async function drawingWithBox(page: Page, title: string) {
  await clickFileTreeCreateAction(page, 'New drawing canvas');
  const draft = page.getByRole('textbox', { name: 'New drawing canvas' });
  await draft.fill(title);
  await draft.press('Enter');
  // Keeps the tab when the next drawing opens.
  const tab = page.getByRole('tab', { name: title, exact: true });
  await expect(tab).toBeVisible();
  await treeItem(page, title).dblclick();
  await expect(tab.locator('.preview-tab')).toHaveCount(0);
  const drawing = await show(page, title);

  await press(page, drawing, 550, 350);
  await page.keyboard.press('r');
  await drag(page, drawing, [500, 200], [600, 280]);
  await expect.poll(() => hasInk(drawing)).toBe(true);
  // Excalidraw makes no undo step of a move by key.
  await page.keyboard.press('ArrowRight');
}

/** Whether the canvas shows a dark stroke. */
function hasInk(drawing: Locator): Promise<boolean> {
  return drawing
    .locator('canvas.static')
    .evaluate((canvas: HTMLCanvasElement) => {
      const { data } = canvas
        .getContext('2d')!
        .getImageData(0, 0, canvas.width, canvas.height);
      for (let i = 0; i < data.length; i += 4) {
        if (data[i + 3] > 200 && data[i] < 100) return true;
      }
      return false;
    });
}

/** Looks at both drawings and ends on the front one. */
async function expectInk(page: Page, ink: { front: boolean; back: boolean }) {
  await expect
    .poll(async () => ({
      back: await hasInk(await show(page, 'Back')),
      front: await hasInk(await show(page, 'Front'))
    }))
    .toEqual(ink);
}

/** A mouse click at the button, whatever lies on top of it there. */
async function answer(page: Page, name: 'Confirm' | 'Cancel') {
  const button = page.getByRole('button', { name, exact: true }).last();
  await expect(button).toBeVisible();
  const box = (await button.boundingBox())!;
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  await expect(button).toHaveCount(0);
}

const waysToClear = {
  'the menu': async (page: Page, drawing: Locator) => {
    await drawing.getByTestId('main-menu-trigger').click();
    await drawing.getByTestId('clear-canvas-button').click();
  },
  'Ctrl+Delete': async (page: Page, drawing: Locator) => {
    await press(page, drawing, 550, 350);
    await page.keyboard.press('ControlOrMeta+Delete');
  }
};

for (const [way, askToClear] of Object.entries(waysToClear)) {
  test(`clearing with ${way} empties only the drawing in view`, async ({
    page
  }) => {
    await boot(page);
    await drawingWithBox(page, 'Front');
    await drawingWithBox(page, 'Back');
    await expectInk(page, { front: true, back: true });

    await askToClear(page, await show(page, 'Front'));
    await answer(page, 'Cancel');
    await expectInk(page, { front: true, back: true });

    await askToClear(page, await show(page, 'Front'));
    await answer(page, 'Confirm');
    await expectInk(page, { front: false, back: true });

    await page.keyboard.press('ControlOrMeta+z');
    await expectInk(page, { front: true, back: true });
  });
}
