/**
 * Copying and pasting a note link, with the browser's own clipboard. A copy
 * goes out as HTML and comes back through the editor's parser.
 */
import { expect, test, type Locator, type Page } from '@playwright/test';
import { openDetailsPanel } from './details-panel';
import { boot, createRootNote, treeItem } from './editor-helpers';

const noteLinks = (editor: Locator) => editor.locator('.wikilink-note-link');

/** A note "Links" with a link to the note "Target" in its text. */
async function openLinks(page: Page) {
  await boot(page);
  await createRootNote(page, 'Target');
  await createRootNote(page, 'Links');
  const editor = page.locator('.ProseMirror').first();
  await editor.click();
  await page.keyboard.type('See [[Target');
  await page.getByRole('option', { name: /Target/ }).click();
  await page.keyboard.type(' first');
  await expect(noteLinks(editor)).toHaveText('Target');
  const target = await noteLinks(editor).getAttribute('data-note-id');
  return { editor, target: target! };
}

async function pasteBelow(page: Page) {
  await page.keyboard.press('ControlOrMeta+End');
  await page.keyboard.press('Enter');
  await page.keyboard.press('ControlOrMeta+v');
}

async function expectLinks(editor: Locator, targets: string[]) {
  await expect
    .poll(() =>
      noteLinks(editor).evaluateAll((links) =>
        links.map((link) => link.getAttribute('data-note-id'))
      )
    )
    .toEqual(targets);
}

test('a copied note link stays one in the same note and in another', async ({
  page
}) => {
  const { editor, target } = await openLinks(page);
  await page.keyboard.press('ControlOrMeta+a');
  await page.keyboard.press('ControlOrMeta+c');
  await pasteBelow(page);
  await expectLinks(editor, [target, target]);
  await expect(
    editor.locator('p', { hasText: 'See Target first' })
  ).toHaveCount(2);

  await createRootNote(page, 'Other');
  const other = page.locator('.ProseMirror:visible');
  await other.click();
  await page.keyboard.press('ControlOrMeta+v');
  await expectLinks(other, [target]);

  await noteLinks(other).click({ modifiers: ['ControlOrMeta'] });
  await expect(treeItem(page, 'Target')).toHaveAttribute(
    'aria-current',
    /page|true/
  );
});

test('a note link copied from the history is one again', async ({
  page,
  browserName
}) => {
  test.skip(
    browserName === 'webkit',
    'Playwright WebKit copies no read-only text by key, on any page'
  );
  const { editor, target } = await openLinks(page);
  await openDetailsPanel(page);
  await page.getByRole('button', { name: 'Refresh history' }).click();
  await page.getByRole('button', { name: /^Edited/ }).click();
  const dialog = page.getByRole('dialog');
  for (const tab of ['Current note', 'Diff']) {
    await dialog.getByRole('tab', { name: tab }).click();
    const link = dialog.locator('.ProseMirror a', { hasText: 'Target' });
    await expect(link).toHaveAttribute(
      'data-note-href',
      `mindstream://note/${target}`
    );
  }
  await dialog.getByRole('tab', { name: 'Current note' }).click();
  await dialog.locator('.ProseMirror p').click({ clickCount: 3 });
  await page.keyboard.press('ControlOrMeta+c');
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await editor.click();
  await pasteBelow(page);
  await expectLinks(editor, [target, target]);
});

test('a cut note link comes back with a paste, also to a note in the trash', async ({
  page
}) => {
  const { editor, target } = await openLinks(page);
  await treeItem(page, 'Target').click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Delete' }).click();
  await expect(editor.locator('.note-link-target-icon')).toHaveCount(1);
  await editor.click();
  await page.keyboard.press('ControlOrMeta+a');
  await page.keyboard.press('ControlOrMeta+x');
  await expectLinks(editor, []);
  await page.keyboard.press('ControlOrMeta+v');
  await pasteBelow(page);
  await expectLinks(editor, [target, target]);
  await expect(editor.locator('.note-link-target-icon')).toHaveCount(2);
});

test('another app gets the title and no address to follow', async ({
  page
}) => {
  const { editor, target } = await openLinks(page);
  const copied = page.evaluate(
    () =>
      new Promise<{ html: string; text: string }>((resolve) =>
        document.addEventListener(
          'copy',
          ({ clipboardData }) =>
            resolve({
              html: clipboardData!.getData('text/html'),
              text: clipboardData!.getData('text/plain')
            }),
          { once: true }
        )
      )
  );
  await page.keyboard.press('ControlOrMeta+a');
  await page.keyboard.press('ControlOrMeta+c');
  const { html, text } = await copied;
  expect(html).toContain('>Target</a>');
  expect(html).not.toContain(' href=');
  expect(text.trim()).toBe(`See [Target](mindstream://note/${target}) first`);

  // The text alone, as another app hands it back, is a link again.
  await page.keyboard.press('Backspace');
  await expectLinks(editor, []);
  await editor.evaluate((element, text) => {
    const clipboardData = new DataTransfer();
    clipboardData.setData('text/plain', text);
    element.dispatchEvent(
      new ClipboardEvent('paste', {
        clipboardData,
        bubbles: true,
        cancelable: true
      })
    );
  }, text);
  await expectLinks(editor, [target]);
});
