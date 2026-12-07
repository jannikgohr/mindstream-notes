import { expect, test, type Page } from '@playwright/test';
import { openDetailsPanel } from './details-panel';
import { boot, createRootNote, fileTree, treeItem } from './editor-helpers';

/**
 * CI-safe tree lifecycle coverage for browser-fallback mode. These tests
 * exercise Svelte UI + the in-memory API only, so they do not require Tauri,
 * native dialogs, Docker, a local sync server, or OS-specific integration.
 */

async function chooseContextItem(page: Page, item: string) {
  const escaped = item.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  await page
    .getByRole('menuitem', { name: new RegExp(`^${escaped}\\b`) })
    .click();
}

test.beforeEach(async ({ page }) => {
  await boot(page);
});

test('filters notes through the favourites source', async ({ page }) => {
  await treeItem(page, 'Welcome').click();
  await page.getByRole('button', { name: 'Add to favourites' }).last().click();

  await page.getByRole('button', { name: 'Favourites', exact: true }).click();
  await expect(treeItem(page, 'Welcome')).toBeVisible();
  await expect(treeItem(page, 'Sprint planning')).toHaveCount(0);
  await expect(treeItem(page, 'Ideas')).toHaveCount(0);

  await page
    .getByRole('button', { name: 'Remove from favourites' })
    .last()
    .click();
  await expect(
    page.getByText('Favourite notes will appear here.')
  ).toBeVisible();
});

test('creates a favourited note from the favourites source', async ({
  page
}) => {
  const title = `Favourite draft ${Date.now()}`;
  await page.getByRole('button', { name: 'Favourites', exact: true }).click();
  // Folders can't be favourited, so this view offers note types only.
  await expect(
    page.getByRole('button', { name: 'New folder', exact: true })
  ).toHaveCount(0);
  await createRootNote(page, title);
  await expect(
    page.getByRole('button', { name: 'Remove from favourites' })
  ).not.toHaveCount(0);

  await page.getByRole('button', { name: 'Home', exact: true }).click();
  await expect(treeItem(page, title)).toBeVisible();
});

test('switching sources keeps the view switcher and main action in place', async ({
  page
}) => {
  const nav = page.getByRole('navigation', { name: 'Primary' });
  const sources = ['Home', 'Favourites', 'Shared', 'Trash'];
  const navTops = async () =>
    Promise.all(
      sources.map(
        async (name) =>
          (await nav.getByRole('button', { name, exact: true }).boundingBox())!
            .y
      )
    );
  const atHome = await navTops();
  const newNote = (await page
    .getByRole('button', { name: 'New note', exact: true })
    .boundingBox())!;
  for (const source of sources) {
    await nav.getByRole('button', { name: source, exact: true }).click();
    expect(await navTops(), source).toEqual(atHome);
    if (source === 'Shared') {
      // Signed out, the row leads to an account instead of standing empty.
      const signIn = (await page
        .getByRole('button', { name: 'Sign in to share', exact: true })
        .boundingBox())!;
      expect(signIn.height).toBe(newNote.height);
      expect(signIn.y).toBe(newNote.y);
    }
  }
  // Trash is selected last: its one action matches the New note button.
  const emptyTrash = (await page
    .getByRole('button', { name: 'Empty trash', exact: true })
    .boundingBox())!;
  expect(emptyTrash.height).toBe(newNote.height);
  expect(emptyTrash.y).toBe(newNote.y);
});

test('moves a note to trash and restores it', async ({ page }) => {
  const title = `Trash restore ${Date.now()}`;
  const tab = page.locator('.dv-tabs-container > .dv-tab', { hasText: title });
  await createRootNote(page, title);
  await expect(tab).toHaveCount(1);

  await treeItem(page, title).click({ button: 'right' });
  await chooseContextItem(page, 'Delete');
  await expect(treeItem(page, title)).toHaveCount(0);
  // Deleting a note closes its tab.
  await expect(tab).toHaveCount(0);

  await page.getByRole('button', { name: 'Trash', exact: true }).click();
  await expect(treeItem(page, title)).toBeVisible();
  // Opened from the trash, it shows read-only, and its tab stays.
  await treeItem(page, title).click();
  await expect(
    page.getByText('This note is in the trash and is read-only.')
  ).toBeVisible();
  await expect(tab).toHaveCount(1);

  await treeItem(page, title).click({ button: 'right' });
  await chooseContextItem(page, 'Restore');
  await expect(treeItem(page, title)).toHaveCount(0);

  await page.getByRole('button', { name: 'Home', exact: true }).click();
  await expect(treeItem(page, title)).toBeVisible();
});

test('empties trash after confirmation', async ({ page }) => {
  const first = `Empty trash A ${Date.now()}`;
  const second = `Empty trash B ${Date.now()}`;
  await createRootNote(page, first);
  await createRootNote(page, second);

  for (const title of [first, second]) {
    await treeItem(page, title).click({ button: 'right' });
    await chooseContextItem(page, 'Delete');
    await expect(treeItem(page, title)).toHaveCount(0);
  }

  await page.getByRole('button', { name: 'Trash', exact: true }).click();
  await expect(treeItem(page, first)).toBeVisible();
  await expect(treeItem(page, second)).toBeVisible();

  await page.getByRole('button', { name: 'Empty trash', exact: true }).click();
  const confirmDialog = page.getByRole('alertdialog');
  await expect(
    confirmDialog.getByRole('heading', { name: 'Empty trash', exact: true })
  ).toBeVisible();
  await confirmDialog
    .getByRole('button', { name: 'Empty trash', exact: true })
    .click();

  await expect(treeItem(page, first)).toHaveCount(0);
  await expect(treeItem(page, second)).toHaveCount(0);
  await expect(page.getByText('Trash is empty.')).toBeVisible();
});

const navButton = (page: Page, name: string) =>
  page
    .getByRole('navigation', { name: 'Primary' })
    .getByRole('button', { name, exact: true });

/** The row around a note's button; it carries the selection highlight. */
const noteRow = (page: Page, title: string) =>
  fileTree(page)
    .locator('[data-note-id]')
    .filter({ has: treeItem(page, title) });

const SELECTED = /(^|\s)bg-accent(\s|$)/;

async function expandAllFolders(page: Page) {
  const expand = page.getByRole('button', {
    name: 'Expand all folders',
    exact: true
  });
  if (await expand.isVisible()) await expand.click();
  await expect(
    page.getByRole('button', { name: 'Collapse all folders', exact: true })
  ).toBeVisible();
}

test('locates the open note from Favourites in Home', async ({ page }) => {
  await expandAllFolders(page);
  await treeItem(page, 'Sprint planning').click();
  await page
    .getByRole('button', { name: 'Collapse all folders', exact: true })
    .click();
  await expect(treeItem(page, 'Sprint planning')).toHaveCount(0);

  await navButton(page, 'Favourites').click();
  await page
    .getByRole('button', { name: 'Locate the open note', exact: true })
    .click();

  await expect(navButton(page, 'Home')).toHaveAttribute('aria-current', 'page');
  await expect(treeItem(page, 'Sprint planning')).toBeInViewport();
  await expect(noteRow(page, 'Sprint planning')).toHaveClass(SELECTED);
});

test('says so when a tag filter hides the open note', async ({ page }) => {
  await expandAllFolders(page);
  await treeItem(page, 'Sprint planning').click();
  await openDetailsPanel(page);
  await page.getByRole('button', { name: 'Add', exact: true }).click();
  const tagInput = page
    .getByRole('dialog', { name: 'Add' })
    .getByPlaceholder('Search or create tag…');
  await tagInput.fill('locate-side');
  await tagInput.press('Enter');
  await expect(
    page.getByRole('button', { name: 'Remove tag locate-side' })
  ).toBeVisible();

  await treeItem(page, 'Welcome').click();
  await page
    .getByRole('button', { name: 'Filter by tag', exact: true })
    .click();
  await page
    .getByRole('dialog', { name: 'Filter by tag' })
    .getByRole('button', { name: 'locate-side', exact: true })
    .click();
  await page.keyboard.press('Escape');
  await expect(treeItem(page, 'Welcome')).toHaveCount(0);

  await page
    .getByRole('button', { name: 'Locate the open note', exact: true })
    .click();
  await expect(
    page
      .getByRole('status')
      .filter({ hasText: "The open note isn't in the file tree." })
  ).toBeVisible();
});

test('Delete after Collapse all leaves the rows it hid alone', async ({
  page
}) => {
  const first = `Delete control A ${Date.now()}`;
  const second = `Delete control B ${Date.now()}`;
  await createRootNote(page, first);
  await createRootNote(page, second);
  await expandAllFolders(page);

  // Two rows inside folders, selected, then hidden by Collapse all.
  await treeItem(page, 'Sprint planning').click({
    modifiers: ['ControlOrMeta']
  });
  await treeItem(page, 'Ideas').click({ modifiers: ['ControlOrMeta'] });
  await expect(noteRow(page, 'Sprint planning')).toHaveClass(SELECTED);
  await expect(noteRow(page, 'Ideas')).toHaveClass(SELECTED);
  await page
    .getByRole('button', { name: 'Collapse all folders', exact: true })
    .click();
  await page.keyboard.press('Delete');

  // Control: the same Delete on two visible selected rows trashes them.
  await treeItem(page, first).click({ modifiers: ['ControlOrMeta'] });
  await treeItem(page, second).click({ modifiers: ['ControlOrMeta'] });
  await page.keyboard.press('Delete');
  await expect(treeItem(page, first)).toHaveCount(0);
  await expect(treeItem(page, second)).toHaveCount(0);
  await expect(page.getByRole('alertdialog')).toHaveCount(0);

  await expandAllFolders(page);
  await expect(treeItem(page, 'Sprint planning')).toBeVisible();
  await expect(treeItem(page, 'Ideas')).toBeVisible();
});
