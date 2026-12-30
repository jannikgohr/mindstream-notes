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
