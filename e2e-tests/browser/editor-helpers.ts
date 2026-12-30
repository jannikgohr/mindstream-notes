import { expect, type Locator, type Page } from '@playwright/test';
import { clickFileTreeCreateAction } from './file-tree-toolbar';

export function fileTree(page: Page): Locator {
  return page.getByRole('group', { name: 'File tree' });
}

export function treeItem(page: Page, name: string): Locator {
  return fileTree(page).getByRole('button', { name, exact: true });
}

export async function createRootNote(page: Page, title: string) {
  await clickFileTreeCreateAction(page, 'New note');
  const draft = page.getByRole('textbox', { name: 'New note' });
  await expect(draft).toBeFocused();
  await draft.fill(title);
  await draft.press('Enter');
  await expect(treeItem(page, title)).toBeVisible();
}

export async function boot(page: Page) {
  await page.goto('/');
  await expect(
    page.getByRole('button', { name: 'Welcome', exact: true })
  ).toBeVisible();
}

/**
 * Wait until the editor is done drawing list items. It remembers the caret
 * when it draws one and sets it again a frame later, so text typed before that
 * lands in the wrong order: "Slashed bullet" as "lashed bulletS". Leaving a
 * list in the middle draws the items below it again.
 */
export async function listItemSettled(page: Page) {
  await expect(
    page.locator('.ProseMirror li .children [data-content-dom]').first()
  ).toBeAttached();
  // The first frame can be the one the item asked for, the second is after it.
  await page.evaluate(
    () =>
      new Promise((resolve) =>
        requestAnimationFrame(() => requestAnimationFrame(resolve))
      )
  );
}

/** Drag a tab, or a group by the empty part of its tab bar, into a group. */
export async function dropOnGroup(
  page: Page,
  handle: Locator,
  group: Locator,
  side: 'left' | 'right' | 'bottom'
) {
  const from = (await handle.boundingBox())!;
  const to = (await group.locator('.dv-content-container').boundingBox())!;
  await page.mouse.move(from.x + 20, from.y + from.height / 2);
  await page.mouse.down();
  await page.mouse.move(
    side === 'left'
      ? to.x + 20
      : side === 'right'
        ? to.x + to.width - 20
        : to.x + to.width / 2,
    side === 'bottom' ? to.y + to.height - 20 : to.y + to.height / 2,
    { steps: 20 }
  );
  await page.mouse.up();
}
