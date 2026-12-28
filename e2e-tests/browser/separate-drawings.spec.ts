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

/** The elements of a drawing with their versions, by way of "Copy". */
async function elementsOf(page: Page, title: string) {
  const drawing = await show(page, title);
  await press(page, drawing, 550, 350);
  await page.keyboard.press('ControlOrMeta+a');
  await page.evaluate(() => navigator.clipboard.writeText(''));
  await page.keyboard.press('ControlOrMeta+c');
  const copied = () => page.evaluate(() => navigator.clipboard.readText());
  await expect.poll(copied).toContain('excalidraw/clipboard');
  const { elements } = JSON.parse(await copied()) as {
    elements: {
      type: string;
      version: number;
      backgroundColor: string;
      link: string | null;
      startBinding?: object | null;
    }[];
  };
  return elements.map((element) => ({
    type: element.type,
    version: element.version,
    backgroundColor: element.backgroundColor,
    link: element.link,
    bound: Boolean(element.startBinding)
  }));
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

test('arrow keys in a note do not change a drawing with an arrow selected', async ({
  page,
  context
}) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await boot(page);
  await drawingWithBox(page, 'Back');
  const drawing = await show(page, 'Back');
  await press(page, drawing, 550, 350);
  await page.keyboard.press('a');
  await drag(page, drawing, [610, 240], [700, 240]);
  const before = await elementsOf(page, 'Back');
  expect(before[1]).toMatchObject({ type: 'arrow', bound: true });

  await treeItem(page, 'Welcome').dblclick();
  const text = page.getByRole('tabpanel', { name: 'Welcome' });
  await text.locator('.ProseMirror').click();
  await page.keyboard.press('ArrowDown');

  expect(await elementsOf(page, 'Back')).toEqual(before);
});

test('Enter in a note does not set a link still being chosen in a drawing', async ({
  page,
  context
}) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await boot(page);
  await drawingWithBox(page, 'Back');
  const drawing = await show(page, 'Back');
  await press(page, drawing, 550, 350);
  await page.keyboard.press('r');
  await drag(page, drawing, [700, 200], [800, 280]);
  const before = await elementsOf(page, 'Back');

  await press(page, drawing, 550, 350);
  await press(page, drawing, 750, 201);
  await page.keyboard.press('ControlOrMeta+k');
  await drawing.getByRole('button', { name: 'Link to object' }).click();
  await expect(drawing.locator('.ElementLinkDialog')).toBeVisible();
  await press(page, drawing, 550, 201);
  await expect(drawing.locator('.ElementLinkDialog input')).toHaveValue(
    /element=/
  );

  await treeItem(page, 'Welcome').dblclick();
  const text = page.getByRole('tabpanel', { name: 'Welcome' });
  await text.locator('.ProseMirror').click();
  await page.keyboard.press('Enter');

  expect(await elementsOf(page, 'Back')).toEqual(before);
});

test('a selected arrow stays selected for the keys of its own drawing', async ({
  page
}) => {
  await boot(page);
  await drawingWithBox(page, 'Front');
  const drawing = await show(page, 'Front');
  await press(page, drawing, 550, 350);
  await page.keyboard.press('ControlOrMeta+a');
  await page.keyboard.press('Delete');
  await expect.poll(() => hasInk(drawing)).toBe(false);
  await page.keyboard.press('a');
  await drag(page, drawing, [500, 240], [600, 240]);
  await expect.poll(() => hasInk(drawing)).toBe(true);
  await page.keyboard.press('ArrowRight');

  // Excalidraw draws its dialogs at the end of the page, not in the drawing.
  await page.keyboard.press('?');
  const help = page.locator('.HelpDialog');
  // The dialog takes the focus a moment after it shows.
  await expect(help.locator(':focus')).toHaveCount(1);
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Escape');
  await expect(help).toHaveCount(0);

  await page.keyboard.press('Delete');
  await expect.poll(() => hasInk(drawing)).toBe(false);
});

test('the eye dropper of one drawing does not colour the one beside it', async ({
  page,
  context
}) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await page.setViewportSize({ width: 1900, height: 900 });
  await boot(page);
  await drawingWithBox(page, 'Front');
  await drawingWithBox(page, 'Back');
  await page.getByRole('button', { name: 'Close Back' }).click();
  await treeItem(page, 'Back').click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Open to the right' }).click();
  const back = await show(page, 'Back');
  const backBefore = await elementsOf(page, 'Back');
  const [frontBefore] = await elementsOf(page, 'Front');

  await page.keyboard.press('i');
  await expect(back.locator('.excalidraw-eye-dropper-backdrop')).toBeVisible();
  await drag(page, back, [540, 300], [545, 305]);
  await expect(back.locator('.excalidraw-eye-dropper-backdrop')).toHaveCount(0);

  const [frontAfter] = await elementsOf(page, 'Front');
  expect(frontAfter.backgroundColor).not.toBe(frontBefore.backgroundColor);
  expect(await elementsOf(page, 'Back')).toEqual(backBefore);
});
