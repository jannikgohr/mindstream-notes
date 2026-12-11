import {
  devices,
  expect,
  test,
  type Locator,
  type Page
} from '@playwright/test';
import { clickFileTreeCreateAction } from './file-tree-toolbar';

/**
 * The Markdown editor pane across form factors. Markdown notes have one
 * editor, the rich-text one: no Source or Split view, and no toggle for them.
 */

/**
 * A device descriptor minus `defaultBrowserType` — Playwright rejects that key
 * in a describe-level `use()` because it would force a new worker, and we only
 * want the UA / viewport / touch emulation anyway.
 */
function emulate(name: string) {
  const { defaultBrowserType: _ignored, ...rest } = devices[name];
  return rest;
}

function modeButton(page: Page): Locator {
  return page.getByRole('button', { name: /^Editor view mode:/ });
}

function wysiwygPane(page: Page): Locator {
  return page.locator('.ProseMirror').first();
}

async function boot(page: Page) {
  await page.goto('/');
  // Scoped rather than exact: on a phone the note list is the whole screen
  // and its rows carry more than the title, while on the desktop a bare
  // "Welcome" match would also hit the tab's "Close Welcome" action.
  const welcome = page
    .locator('.mobile-note-list, [role="group"][aria-label="File tree"]')
    .getByRole('button', { name: /Welcome/ })
    .first();
  await expect(welcome).toBeVisible();
  // Narrow layouts (phone, small window) open on the note LIST — the editor
  // mounts only once a note is picked. Wide layouts restore the Welcome note
  // already open, where this branch is skipped.
  if (!(await wysiwygPane(page).isVisible())) await welcome.click();
  await expect(wysiwygPane(page)).toBeVisible();
}

test.describe('wide viewport', () => {
  test('offers no view modes for a Markdown note', async ({ page }) => {
    await boot(page);
    await expect(page.getByRole('toolbar').first()).toBeVisible();
    await expect(modeButton(page)).toHaveCount(0);
    await expect(page.locator('.cm-content')).toHaveCount(0);

    await page.getByRole('button', { name: 'Open settings' }).click();
    await page.getByRole('button', { name: 'Editor', exact: true }).click();
    await expect(page.getByText('Tab size', { exact: true })).toBeVisible();
    for (const name of ['WYSIWYG', 'Source', 'Split'])
      await expect(page.getByRole('button', { name, exact: true })).toHaveCount(
        0
      );
  });

  test('a wrapped title keeps every line through a resize', async ({
    page
  }) => {
    const loops: string[] = [];
    page.on('pageerror', (error) => {
      if (error.message.includes('ResizeObserver loop'))
        loops.push(error.message);
    });
    await page.addInitScript(() =>
      window.addEventListener('error', (event) => {
        if (event.message.includes('ResizeObserver loop'))
          (window as unknown as { roLoops?: number }).roLoops =
            ((window as unknown as { roLoops?: number }).roLoops ?? 0) + 1;
      })
    );
    await boot(page);
    // A new note: Welcome opens on a heading with its own name, which
    // stands in for the title field.
    await clickFileTreeCreateAction(page, 'New note');
    const draft = page.getByRole('textbox', { name: 'New note' });
    await draft.fill('A title long enough to wrap '.repeat(6).trim());
    await draft.press('Enter');
    const title = page.getByRole('textbox', {
      name: 'Note title',
      exact: true
    });
    await expect(title).toBeVisible();
    const clipped = () =>
      title.evaluate((field) => field.scrollHeight > field.clientHeight + 1);

    await expect.poll(clipped).toBe(false);
    await page.setViewportSize({ width: 900, height: 800 });
    await expect.poll(clipped).toBe(false);
    // Measuring inside the observer's callback would report a loop.
    expect(loops).toEqual([]);
    expect(
      await page.evaluate(
        () => (window as unknown as { roLoops?: number }).roLoops ?? 0
      )
    ).toBe(0);
  });

  test('clicking the empty bottom of the editor focuses the document end', async ({
    page
  }) => {
    await boot(page);
    const pane = page
      .locator('.themed-scrollbar')
      .filter({ has: wysiwygPane(page) })
      .first();
    const box = await pane.boundingBox();
    if (!box) throw new Error('editor pane has no bounding box');

    const marker = ` bottom focus ${Date.now()}`;
    await page.mouse.click(box.x + box.width / 2, box.y + box.height - 8);
    await page.keyboard.insertText(marker);

    await expect
      .poll(async () =>
        ((await wysiwygPane(page).innerText()) ?? '')
          .trimEnd()
          .endsWith(marker.trim())
      )
      .toBe(true);
  });
});

test.describe('mobile phone', () => {
  test.use(emulate('Pixel 5'));

  test('the note header holds no mode toggle', async ({ page }) => {
    await boot(page);
    const header = page
      .locator('header')
      .filter({ has: page.getByRole('button', { name: 'Back to notes' }) });
    await expect(header).toBeVisible();
    await expect(modeButton(page)).toHaveCount(0);

    // The editor pane starts directly under the header.
    const headerBox = await header.boundingBox();
    const paneBox = await page
      .locator('main .themed-scrollbar')
      .first()
      .boundingBox();
    expect(headerBox).not.toBeNull();
    expect(paneBox).not.toBeNull();
    expect(paneBox!.y).toBeCloseTo(headerBox!.y + headerBox!.height, 0);
  });

  /**
   * Regression: NoteKindRenderer used to re-run its loader effect on every
   * tree-store write, nulling the loaded component and remounting NoteEditor
   * — roughly twice a second on mobile, because the remount itself wrote to
   * the tree.
   */
  test('keeps the editor mounted while idle', async ({ page }) => {
    await boot(page);
    // A remount loop replaces the ProseMirror element; a stable editor keeps
    // the same node.
    const marker = 'data-remount-probe';
    await wysiwygPane(page).evaluate(
      (el, attr) => el.setAttribute(attr, '1'),
      marker
    );
    await page.waitForTimeout(3000);
    await expect(wysiwygPane(page)).toHaveAttribute(marker, '1');
  });
});
