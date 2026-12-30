import { expect, test, type Page } from '@playwright/test';
import { PDFDocument } from 'pdf-lib';
import { setTemplateFolder } from './template-sources';

/**
 * The mobile shell's chrome, which follows the desktop's: the create bar
 * shows the default kind and pinned kinds and its sortable menu changes both,
 * and the note details sheet reads once. native-only-controls.spec.ts covers
 * the vault sheet.
 *
 * The mobile shell is chosen from navigator.userAgent (see lib/platform.ts).
 */

const ANDROID_UA =
  'Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 ' +
  '(KHTML, like Gecko) Chrome/126.0.0.0 Mobile Safari/537.36';

test.use({
  userAgent: ANDROID_UA,
  viewport: { width: 412, height: 915 },
  hasTouch: true
});

test('the create menu pins quick buttons and sorts the default to the top', async ({
  page
}) => {
  await page.goto('/');
  await expect(
    page.getByRole('button', { name: 'New note', exact: true })
  ).toBeVisible();
  await expect(
    page.getByRole('button', { name: 'New folder', exact: true })
  ).toBeVisible();

  await page
    .getByRole('button', { name: 'Show everything you can create' })
    .click();
  const menu = page.getByRole('dialog', { name: 'Create' });
  // Pins can be many: unpinning one takes its quick button away.
  const pinFolder = menu.getByRole('button', {
    name: 'Show New folder beside the button'
  });
  await expect(pinFolder).toHaveAttribute('aria-pressed', 'true');
  await pinFolder.click();
  await expect(pinFolder).toHaveAttribute('aria-pressed', 'false');
  // Dragging a type to the top makes it the default, and the list says so
  // before the drop: the marker reads "Default" and the old default loses it.
  const handle = menu.getByRole('button', {
    name: 'Move New handwritten note'
  });
  const top = menu.locator('[data-create-row]').first();
  const from = (await handle.boundingBox())!;
  const to = (await top.boundingBox())!;
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  await page.mouse.move(from.x + from.width / 2, to.y + 4, { steps: 12 });
  await expect(menu.locator('.border-dashed')).toHaveText('Default');
  await expect(menu.locator('[data-create-row="note"]')).not.toContainText(
    'Default'
  );
  await page.mouse.up();
  await expect(menu.locator('[data-create-row]').first()).toContainText(
    'New handwritten note'
  );
  // The sheet covers the scrim's centre once user templates are listed.
  await page
    .getByRole('button', { name: 'Close action menu' })
    .first()
    .click({ position: { x: 8, y: 8 } });

  const main = page.getByRole('button', {
    name: 'New handwritten note',
    exact: true
  });
  await expect(main).toBeVisible();
  await expect(
    page.getByRole('button', { name: 'New folder', exact: true })
  ).toHaveCount(0);

  // Both choices are the device's toolbar order, so they survive a reload.
  await page.reload();
  await expect(main).toBeVisible();
  await expect(
    page.getByRole('button', { name: 'New folder', exact: true })
  ).toHaveCount(0);
});

test('note details open as one sheet with a single heading', async ({
  page
}) => {
  await page.goto('/');
  await page
    .locator('.mobile-note-list')
    .getByRole('button', { name: /Welcome/ })
    .first()
    .click();
  await page.getByRole('button', { name: 'Show note details' }).click();
  const sheet = page.getByRole('dialog', { name: 'Note details' });
  await expect(sheet).toBeVisible();
  await expect(
    sheet.getByRole('heading', { name: 'Note details' })
  ).toHaveCount(1);
});

test('plugin create actions keep their IDs in a separate mobile layout', async ({
  page
}) => {
  const desktopKey = 'notes-app:file-tree-create-toolbar:v1';
  const mobileKey = 'notes-app:mobile-create-toolbar:v1';
  const pluginId = 'plugin:com.mindstream.templates.core:new-from-template';
  const desktop = {
    toolbar: ['note', 'folder'],
    more: ['drawing', 'ink', 'kanban', 'pdf', pluginId]
  };
  await page.addInitScript(
    ({ desktopKey, desktop }) => {
      if (!localStorage.getItem(desktopKey))
        localStorage.setItem(desktopKey, JSON.stringify(desktop));
    },
    { desktopKey, desktop }
  );
  await page.goto('/');
  await setTemplateFolder(page);
  await page
    .getByRole('button', { name: 'Show everything you can create' })
    .click();
  const menu = page.getByRole('dialog', { name: 'Create' });
  await expect(
    menu.getByRole('button', { name: 'New from template', exact: true })
  ).toBeVisible();
  await menu
    .getByRole('button', { name: 'Show New from template beside the button' })
    .click();
  const handle = menu.getByRole('button', { name: 'Move New from template' });
  await handle.focus();
  await handle.press('ArrowUp');
  await handle.press('ArrowUp');
  await expect(menu.locator('[data-create-row]').first()).toHaveAttribute(
    'data-create-row',
    pluginId
  );
  // The sheet covers the scrim's centre once user templates are listed.
  await page
    .getByRole('button', { name: 'Close action menu' })
    .first()
    .click({ position: { x: 8, y: 8 } });
  const stored = await page.evaluate(
    ({ desktopKey, mobileKey }) => ({
      desktop: JSON.parse(localStorage.getItem(desktopKey)!),
      mobile: JSON.parse(localStorage.getItem(mobileKey)!)
    }),
    { desktopKey, mobileKey }
  );
  expect(stored.desktop).toEqual(desktop);
  expect(stored.mobile.toolbar[0]).toBe(pluginId);
  await page.reload();
  // The template source and the saved toolbar order both survive a reload.
  await expect(
    page.getByRole('button', { name: 'New from template', exact: true })
  ).toBeVisible();
  const reloaded = await page.evaluate(
    (mobileKey) => JSON.parse(localStorage.getItem(mobileKey)!),
    mobileKey
  );
  expect(reloaded.toolbar[0]).toBe(pluginId);
});

test('plugin docs and permissions take the full phone screen', async ({
  page
}) => {
  await page.goto('/');
  await page.getByRole('button', { name: 'Settings' }).first().click();
  await page.getByRole('button', { name: /^Plugins/ }).click();

  // Permissions slide up as a sheet with full-width rows.
  await page.getByRole('button', { name: 'Permissions' }).first().click();
  const sheet = page.getByRole('dialog', { name: 'Permissions' });
  await expect(sheet).toBeVisible();
  await expect(sheet.getByRole('listitem').first()).toBeVisible();
  // Measured once it has finished sliding up.
  await expect
    .poll(async () => {
      const box = (await sheet.boundingBox())!;
      return [box.width, Math.round(box.y + box.height)];
    })
    .toEqual([412, 915]);
  await sheet.getByRole('button', { name: 'Close' }).click();
  await expect(sheet).toBeHidden();

  // Docs open on their first section, with the text the whole width. The
  // Contents menu switches sections in place, and Back closes the docs.
  await page
    .getByRole('group', { name: 'Templates', exact: true })
    .getByRole('button', { name: /documentation/i })
    .click();
  const docs = page.getByRole('dialog', { name: 'Templates' });
  await docs.getByRole('button', { name: 'Contents' }).click();
  const sections = docs.getByRole('menuitemradio');
  await expect(sections).toHaveCount(2);
  await expect(sections.first()).toHaveAttribute('aria-checked', 'true');
  await sections.nth(1).click();
  await expect(sections).toHaveCount(0);
  const heading = docs.getByRole('heading', { name: 'Placeholders' });
  await expect(heading).toBeVisible();
  expect((await heading.boundingBox())!.width).toBeGreaterThan(300);
  await docs.getByRole('button', { name: 'Back' }).click();
  await expect(docs).toBeHidden();
});

test('system back closes sheets and menus before leaving the screen', async ({
  page
}) => {
  await page.goto('/');
  const newNote = page.getByRole('button', { name: 'New note', exact: true });
  await expect(newNote).toBeVisible();

  await page.getByRole('button', { name: 'Sort and filter' }).click();
  const options = page.getByRole('dialog', { name: 'Sort and filter' });
  await expect(options).toBeVisible();
  await page.goBack();
  await expect(options).toBeHidden();

  await page.getByRole('button', { name: 'New folder', exact: true }).click();
  const name = page.getByRole('dialog', { name: 'New folder' });
  await expect(name).toBeVisible();
  await page.goBack();
  await expect(name).toBeHidden();
  await expect(newNote).toBeVisible();

  await page
    .locator('.mobile-note-list')
    .getByRole('button', { name: /Welcome/ })
    .first()
    .click();
  await page.getByRole('button', { name: 'Show note details' }).click();
  const details = page.getByRole('dialog', { name: 'Note details' });
  await expect(details).toBeVisible();
  await page.goBack();
  await expect(details).toBeHidden();
  await expect(
    page.getByRole('button', { name: 'Back to notes' })
  ).toBeVisible();
  await page.goBack();
  await expect(newNote).toBeVisible();
});

test('a small phone gathers the plugin views so the folder name fits', async ({
  page
}) => {
  await page.setViewportSize({ width: 360, height: 780 });
  await page.goto('/');
  await page.getByRole('button', { name: 'New folder', exact: true }).click();
  await page
    .getByRole('dialog')
    .getByRole('textbox')
    .fill('Quarterly planning');
  await page.keyboard.press('Enter');
  await page
    .locator('.mobile-note-list')
    .getByRole('button', { name: 'Quarterly planning' })
    .first()
    .click();
  const current = page
    .getByRole('navigation', { name: 'Folder path' })
    .locator('[aria-current="page"]');
  await expect(current).toHaveText('Quarterly planning');
  const cut = await current
    .getByText('Quarterly planning')
    .evaluate((el) => el.scrollWidth - el.clientWidth);
  expect(cut).toBe(0);

  // Back closes the menu and stays in the folder.
  const views = page.getByRole('button', { name: 'Views', exact: true });
  await views.click();
  await expect(page.getByRole('menuitem', { name: 'Graph' })).toBeVisible();
  await page.goBack();
  await expect(page.getByRole('menu')).toBeHidden();
  await expect(current).toHaveText('Quarterly planning');

  await views.click();
  await page.getByRole('menuitem', { name: 'Graph' }).click();
  await expect(page.getByRole('heading', { name: 'Graph' })).toBeVisible();

  await page.goBack();
  await page.setViewportSize({ width: 412, height: 915 });
  await expect(
    page.getByRole('button', { name: 'Journal', exact: true })
  ).toBeVisible();
  await expect(
    page.getByRole('button', { name: 'Views', exact: true })
  ).toHaveCount(0);
});

async function importA4(page: Page) {
  await page.goto('/');
  const pdf = await PDFDocument.create();
  pdf.addPage([595, 842]);
  const chooser = page.waitForEvent('filechooser');
  await page
    .getByRole('button', { name: 'Show everything you can create' })
    .click();
  await page
    .getByRole('dialog', { name: 'Create' })
    .getByRole('button', { name: 'Import PDF', exact: true })
    .click();
  await (
    await chooser
  ).setFiles({
    name: 'Contract.pdf',
    mimeType: 'application/pdf',
    buffer: Buffer.from(await pdf.save())
  });
  const canvas = page.locator('.pdf-page-scroller canvas').first();
  await expect(canvas).toBeVisible();
  return canvas;
}

test('a PDF opens fitted to the width of a phone', async ({ page }) => {
  const canvas = await importA4(page);
  const { x, width } = (await canvas.boundingBox())!;
  expect(x).toBeGreaterThanOrEqual(0);
  expect(x + width).toBeLessThanOrEqual(412);
});

test('a narrow phone reaches every handwriting tool', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await page.goto('/');
  await page
    .getByRole('button', { name: 'Show everything you can create' })
    .click();
  await page
    .getByRole('dialog', { name: 'Create' })
    .getByRole('button', { name: 'New handwritten note', exact: true })
    .click();
  await page.getByRole('dialog').getByRole('textbox').fill('Sketch');
  await page.keyboard.press('Enter');

  // Clicks, because a button under another one is still visible.
  await page.getByRole('button', { name: 'Ink settings' }).click();
  const menu = page.getByRole('menu', { name: 'Ink settings' });
  await expect(menu.getByText('Recognized text')).toBeInViewport({ ratio: 1 });
  await page.getByRole('button', { name: 'Ink settings' }).click();
  await page.getByRole('button', { name: 'Pages', exact: true }).click();
  await expect(
    page.getByRole('region', { name: 'Pages', exact: true })
  ).toBeVisible();
});

test.describe('on a tablet', () => {
  test.use({ viewport: { width: 1280, height: 800 } });

  test('the list stays beside the open note, which a list tap replaces', async ({
    page
  }) => {
    await page.goto('/');
    const list = page.locator('.mobile-note-list');
    await list
      .getByRole('button', { name: /Welcome/ })
      .first()
      .click();
    await expect(page.locator('.ProseMirror')).toContainText('fallback mode');
    await expect(list).toBeVisible();
    await expect(
      list.getByRole('button', { name: /Welcome/ }).first()
    ).toHaveAttribute('aria-current', 'true');

    // The list swaps the note in place, so Back walks the folder out with
    // Ideas still open, and only then closes it.
    await list.getByRole('button', { name: 'Personal' }).click();
    await list.getByRole('button', { name: /Ideas/ }).first().click();
    await expect(
      list.getByRole('button', { name: /Ideas/ }).first()
    ).toHaveAttribute('aria-current', 'true');
    await page.goBack();
    await expect(list.getByRole('button', { name: 'Personal' })).toBeVisible();
    await expect(
      page.getByRole('button', { name: 'Back to notes' })
    ).toBeVisible();
    await page.goBack();
    await expect(page.getByText('Open a note from the list.')).toBeVisible();
  });

  test('portrait hides the list behind the note, landscape shows it', async ({
    page
  }) => {
    await page.setViewportSize({ width: 800, height: 1280 });
    await page.goto('/');
    const list = page.locator('.mobile-note-list');
    await list
      .getByRole('button', { name: /Welcome/ })
      .first()
      .click();
    await expect(page.locator('.ProseMirror')).toContainText('fallback mode');
    await expect(list).toBeHidden();

    // Shown on request; picking a note hides it again.
    await page.getByRole('button', { name: 'Show note list' }).click();
    await list.getByRole('button', { name: 'Personal' }).click();
    await list.getByRole('button', { name: /Ideas/ }).first().click();
    await expect(list).toBeHidden();
    // Even when the pick is the note already open.
    await page.getByRole('button', { name: 'Show note list' }).click();
    await list.getByRole('button', { name: /Ideas/ }).first().click();
    await expect(list).toBeHidden();

    await page.setViewportSize({ width: 1280, height: 800 });
    await expect(list).toBeVisible();
    await page.getByRole('button', { name: 'Hide note list' }).click();
    await expect(list).toBeHidden();

    // Back to an empty pane brings the list back.
    await page.goBack();
    await page.goBack();
    await expect(page.getByText('Open a note from the list.')).toBeVisible();
    await expect(list).toBeVisible();

    // A plugin view opened from the list's toolbar hides it too.
    await page.setViewportSize({ width: 800, height: 1280 });
    await list.getByRole('button', { name: 'Personal' }).click();
    await list.getByRole('button', { name: /Ideas/ }).first().click();
    await expect(list).toBeHidden();
    await page.getByRole('button', { name: 'Show note list' }).click();
    await page.getByRole('button', { name: 'Views', exact: true }).click();
    await page.getByRole('menuitem', { name: 'Graph' }).click();
    await expect(page.getByRole('heading', { name: 'Graph' })).toBeVisible();
    await expect(list).toBeHidden();
    // Even when it is the view already open.
    await page.getByRole('button', { name: 'Show note list' }).click();
    await page.getByRole('button', { name: 'Views', exact: true }).click();
    await page.getByRole('menuitem', { name: 'Graph' }).click();
    await expect(list).toBeHidden();
  });

  test('a PDF that fits beside the list opens at its own size', async ({
    page
  }) => {
    await importA4(page);
    await expect(page.getByText('100%', { exact: true })).toBeVisible();
  });

  test('rotating to portrait closes a sheet the hidden list had open', async ({
    page
  }) => {
    await page.goto('/');
    const list = page.locator('.mobile-note-list');
    await list
      .getByRole('button', { name: /Welcome/ })
      .first()
      .click();
    await expect(page.locator('.ProseMirror')).toContainText('fallback mode');
    await list
      .locator('li')
      .filter({ has: page.getByRole('button', { name: /Welcome/ }) })
      .getByRole('button', { name: 'More actions' })
      .click();
    await page.getByRole('menuitem', { name: 'Rename' }).click();
    const sheet = page.getByRole('dialog', { name: 'Rename note' });
    await expect(sheet).toBeVisible();

    await page.setViewportSize({ width: 800, height: 1280 });
    await expect(list).toBeHidden();
    await expect(sheet).toBeHidden();
    // The sheet gave its Back level up, so Back closes the note.
    await page.goBack();
    await expect(page.getByText('Open a note from the list.')).toBeVisible();
  });
});
