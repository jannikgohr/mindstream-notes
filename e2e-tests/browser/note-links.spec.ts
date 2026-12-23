/**
 * How a note link breaks across lines. Needs a real layout, so it lives here
 * and not beside the plugin's unit tests.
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
