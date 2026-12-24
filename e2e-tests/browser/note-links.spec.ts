/**
 * How a note link breaks across lines, and where the caret at its start is
 * drawn. Needs a real layout, so it lives here and not beside the plugin's
 * unit tests.
 */
import { expect, test } from '@playwright/test';
import { boot, createRootNote, treeItem } from './editor-helpers';

test('the icon of a missing note stays on the line its link starts on', async ({
  page
}) => {
  await boot(page);
  await createRootNote(page, 'Missing note');
  await createRootNote(page, 'Links');
  const editor = page.locator('.ProseMirror').first();
  await editor.click();
  await page.keyboard.type('Some words before [[Missing');
  await page.getByRole('option', { name: /Missing note/ }).click();
  await treeItem(page, 'Missing note').click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Delete' }).click();
  const paragraph = editor.locator('p', { hasText: 'Some words before' });
  const icon = paragraph.getByRole('img');
  await expect(icon).toBeVisible();

  const layouts = await paragraph.evaluate((p) => {
    const icon = p.querySelector('.note-link-target-icon svg')!;
    const link = p.querySelector('.wikilink-note-link')!;
    const seen = { together: 0, split: 0, wrapped: 0 };
    for (let width = 120; width <= 480; width += 2) {
      p.style.width = `${width}px`;
      const start = link.getClientRects()[0];
      const { top, bottom } = icon.getBoundingClientRect();
      const middle = (top + bottom) / 2;
      const together = start.top < middle && middle < start.bottom;
      seen[together ? 'together' : 'split']++;
      if (start.top > p.getBoundingClientRect().top + start.height)
        seen.wrapped++;
    }
    return seen;
  });
  expect(layouts.split).toBe(0);
  // Both kinds of layout were among them.
  expect(layouts.wrapped).toBeGreaterThan(0);
  expect(layouts.wrapped).toBeLessThan(layouts.together);
});

for (const [where, before] of [
  ['after text', 'Some words '],
  ['at the start of a line', ''],
  ['after a line break', 'ab\n']
]) {
  test(`the caret at the start of a link ${where} is at its edge or its text`, async ({
    page
  }) => {
    await boot(page);
    await createRootNote(page, 'Target');
    await createRootNote(page, 'Links');
    const editor = page.locator('.ProseMirror').first();
    await editor.click();
    const [text, broken] = before.split('\n');
    await page.keyboard.type(text);
    if (broken !== undefined) await page.keyboard.press('Shift+Enter');
    await page.keyboard.type('[[Target');
    await page.getByRole('option', { name: /Target/ }).click();
    await page.keyboard.press('Home');
    if (broken === undefined)
      for (const _ of text) await page.keyboard.press('ArrowRight');

    /** Pixels from the caret's bar to the link's left edge, and to its text
     *  behind the brackets. */
    const distances = () =>
      editor.evaluate((root) => {
        const link = root.querySelector('.wikilink-note-link')!;
        const text = document.createRange();
        text.selectNodeContents(link);
        const cursor = root.querySelector('.prosemirror-virtual-cursor')!;
        const box = cursor.getBoundingClientRect();
        // A foot to the left has the bar at its right end.
        const bar = cursor.matches('.prosemirror-virtual-cursor-left')
          ? box.right
          : box.left;
        return {
          edge: Math.abs(bar - link.getBoundingClientRect().left),
          text: Math.abs(bar - text.getBoundingClientRect().left)
        };
      });
    await expect(editor).toHaveAttribute('data-wikilink-boundary', 'outside');
    expect((await distances()).edge).toBeLessThan(2);
    await page.keyboard.press('ArrowRight');
    await expect(editor).toHaveAttribute('data-wikilink-boundary', 'inside');
    expect((await distances()).text).toBeLessThan(2);
  });
}

test('a link in a note open to read never takes the place of the app', async ({
  page,
  context
}) => {
  await context.route('https://example.com/**', (route) =>
    route.fulfill({ body: 'example' })
  );
  await boot(page);
  await createRootNote(page, 'Links');
  const editor = page.locator('.ProseMirror').first();
  await editor.click();
  await editor.evaluate((element) => {
    const clipboardData = new DataTransfer();
    clipboardData.setData(
      'text/plain',
      '[Web](https://example.com/)\n\n[Page](other/page.md)\n\n[Code](javascript:document.title="ran")'
    );
    element.dispatchEvent(
      new ClipboardEvent('paste', {
        clipboardData,
        bubbles: true,
        cancelable: true
      })
    );
  });
  const code = editor.getByText('Code', { exact: true });
  await expect(code).not.toHaveAttribute('href');
  await code.hover();
  const popover = page.locator('.milkdown-link-preview a');
  await expect(popover).toHaveText('javascript:document.title="ran"');
  await popover.click();

  await treeItem(page, 'Links').click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Delete' }).click();
  await page.getByRole('button', { name: 'Trash', exact: true }).click();
  await page.getByRole('button', { name: 'Links', exact: true }).click();
  const read = page.locator('.ProseMirror[contenteditable="false"]');
  await read.getByText('Code', { exact: true }).click();
  await read.getByText('Page', { exact: true }).click();
  const opened = context.waitForEvent('page');
  await read.getByText('Web', { exact: true }).click();
  await (await opened).waitForURL('https://example.com/');

  await expect(read).toBeVisible();
  expect(new URL(page.url()).pathname).toBe('/');
  await expect(page).not.toHaveTitle('ran');
  expect(context.pages()).toHaveLength(2);
});
