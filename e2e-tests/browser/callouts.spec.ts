/**
 * Where a click or End puts the caret on a callout's title line. Needs a real
 * layout, so it lives here and not beside the plugin's unit tests.
 */
import { expect, test, type Page } from '@playwright/test';
import { boot, createRootNote } from './editor-helpers';

async function openCallout(page: Page, markdown: string) {
  await boot(page);
  await createRootNote(page, 'Callouts');
  const editor = page.locator('.ProseMirror').first();
  await editor.click();
  await page.keyboard.press('ControlOrMeta+a');
  // Pasted plain text is read as Markdown.
  await editor.evaluate((element, text) => {
    const data = new DataTransfer();
    data.setData('text/plain', `Before.\n\n${text}`);
    element.dispatchEvent(
      new ClipboardEvent('paste', {
        clipboardData: data,
        bubbles: true,
        cancelable: true
      })
    );
  }, markdown);
  // The marker hides once the caret leaves the callout.
  await editor.getByText('Before.', { exact: true }).click();
  const callout = editor.locator('blockquote');
  await expect(callout.locator('.callout-marker-hidden')).not.toHaveCount(0);
  return callout;
}

test('typing after a click on the left edge of a title keeps the callout', async ({
  page
}) => {
  const callout = await openCallout(page, '> [!tip] Tip\n> Body.\n');
  const title = await callout.locator('.callout-title').boundingBox();
  await page.mouse.click(title!.x + 1, title!.y + title!.height / 2);
  await page.keyboard.type('X');
  await expect(callout).toHaveAttribute('data-callout', 'tip');
  await expect(callout.locator('.callout-title')).toHaveText(/^\s*XTip$/);
});

test('a click right of a default title goes to the title, and typing names it', async ({
  page
}) => {
  const callout = await openCallout(page, '> [!tip]\n> Body.\n');
  const title = await callout.locator('.callout-default-title').boundingBox();
  await page.mouse.click(title!.x + title!.width + 40, title!.y + 2);
  await page.keyboard.type('Named');
  await expect(callout).toHaveAttribute('data-callout', 'tip');
  await expect(callout.locator('.callout-title')).toHaveText(/^\s*Named$/);
  await expect(callout).toContainText('Body.');
});

test('End on the line of a callout without a title stays in the title, and auto-pair still pairs', async ({
  page
}) => {
  const callout = await openCallout(page, '> [!tip]\n> Body.\n');
  // Pressing the icon puts the caret on the type.
  await callout.locator('.callout-icon').click();
  await page.keyboard.press('End');
  await page.keyboard.press('End');
  await page.keyboard.type('(Named');
  await expect(callout).toHaveAttribute('data-callout', 'tip');
  await expect(callout.locator('.callout-title')).toHaveText(/^\s*\(Named\)$/);
  await expect(callout).toContainText('Body.');
});

test('a screen reader hears the type of a callout once, with or without a title', async ({
  page
}) => {
  const callout = await openCallout(
    page,
    '> [!warning] Read this\n> Body.\n\nBetween.\n\n> [!tip]\n> Body.\n'
  );
  await expect(callout.first()).toMatchAriaSnapshot(`
    - blockquote:
      - paragraph:
        - img "Warning"
        - text: Read this Body.
  `);
  // The marker says it while the caret is on its line.
  await callout.first().locator('.callout-title').click();
  await expect(callout.first()).toContainText('[!warning]');
  await expect(callout.first().getByRole('img')).toHaveCount(0);
  await expect(callout.last().getByRole('img')).toHaveCount(0);
  await expect(callout.last()).toMatchAriaSnapshot(`
    - blockquote:
      - paragraph: Tip Body.
  `);
});
