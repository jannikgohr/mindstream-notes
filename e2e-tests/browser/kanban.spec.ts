import { expect, test, type Page } from '@playwright/test';
import { clickFileTreeCreateAction } from './file-tree-toolbar';

test.beforeEach(async ({ page }) => {
  await page.goto('/');
  await expect(
    page.getByRole('button', { name: 'Welcome', exact: true })
  ).toBeVisible();
});

async function newBoard(page: Page) {
  await clickFileTreeCreateAction(page, 'New Kanban board');
  const draft = page.getByRole('textbox', { name: 'New note' });
  await draft.fill(`Board ${Date.now()}`);
  await draft.press('Enter');
}

/**
 * Adds a card and waits for its editor. The editor focuses its title a moment
 * after it opens, and Escape closes it only when the focus is inside.
 */
async function addCard(page: Page) {
  await page
    .getByRole('button', { name: 'Add card', exact: true })
    .first()
    .click();
  const editor = page.locator('.kanban-card-editor');
  await expect(editor.getByRole('textbox').first()).toBeFocused();
  return editor;
}

test('opens Kanban search from the active-note search hotkey', async ({
  page
}) => {
  const title = `Board ${Date.now()}`;

  await clickFileTreeCreateAction(page, 'New Kanban board');
  const draft = page.getByRole('textbox', { name: 'New note' });
  await expect(draft).toBeFocused();
  await draft.fill(title);
  await draft.press('Enter');

  await expect(
    page.getByRole('button', { name: title, exact: true })
  ).toBeVisible();
  await expect(
    page.getByRole('toolbar', { name: 'Kanban board toolbar' })
  ).toBeVisible();

  await page.keyboard.press('Control+F');

  await expect(page.getByPlaceholder('Search Kanban cards')).toBeVisible();
  // Scoped to the filter bar: "List" and "Priority" are ordinary words that
  // also appear in other editors' chrome elsewhere in the document.
  const filters = page.getByLabel('Kanban filters');
  await expect(filters.getByText('List', { exact: true })).toBeVisible();
  await expect(filters.getByText('Priority', { exact: true })).toBeVisible();
});

test('undoes and redoes board changes from the keyboard', async ({ page }) => {
  await clickFileTreeCreateAction(page, 'New Kanban board');
  const draft = page.getByRole('textbox', { name: 'New note' });
  await draft.fill(`Board ${Date.now()}`);
  await draft.press('Enter');
  const toolbar = page.getByRole('toolbar', { name: 'Kanban board toolbar' });
  const undo = toolbar.getByRole('button', { name: 'Undo', exact: true });
  const redo = toolbar.getByRole('button', { name: 'Redo', exact: true });
  await expect(undo).toBeDisabled();

  const cardEditor = await addCard(page);
  await expect(undo).toBeEnabled();
  // Close the card editor so the keys reach the board, not a text field.
  await page.keyboard.press('Escape');
  await expect(cardEditor).toBeHidden();

  await page.keyboard.press('Control+z');
  await expect(undo).toBeDisabled();
  await expect(redo).toBeEnabled();
  await page.keyboard.press('Control+y');
  await expect(undo).toBeEnabled();
  await expect(redo).toBeDisabled();
});

test('undo in a board text field undoes the typing, not the board', async ({
  page
}) => {
  await clickFileTreeCreateAction(page, 'New Kanban board');
  const draft = page.getByRole('textbox', { name: 'New note' });
  await draft.fill(`Board ${Date.now()}`);
  await draft.press('Enter');
  const toolbar = page.getByRole('toolbar', { name: 'Kanban board toolbar' });
  const undo = toolbar.getByRole('button', { name: 'Undo', exact: true });
  const cardEditor = await addCard(page);
  await expect(undo).toBeEnabled();
  await page.keyboard.press('Escape');
  await expect(cardEditor).toBeHidden();

  await page.keyboard.press('Control+F');
  const search = page.getByPlaceholder('Search Kanban cards');
  await search.pressSequentially('abc');
  await page.keyboard.press('Control+z');

  await expect(search).not.toHaveValue('abc');
  await expect(undo).toBeEnabled();
});

test('drags a card by its linked note, which a click opens', async ({
  page
}) => {
  await clickFileTreeCreateAction(page, 'New Kanban board');
  const draft = page.getByRole('textbox', { name: 'New note' });
  await draft.fill(`Board ${Date.now()}`);
  await draft.press('Enter');
  await addCard(page);
  await page.getByPlaceholder('Search notes').fill('Welcome');
  await page.getByRole('option', { name: /Welcome/ }).click();
  await page.keyboard.press('Escape');

  const lists = page.locator('[data-kanban-column-cards]');
  const chip = (list: number) =>
    lists.nth(list).getByRole('button', { name: 'Open linked note' });
  await expect(chip(0)).toBeVisible();
  await chip(0).dragTo(lists.nth(1));
  await expect(chip(1)).toBeVisible();
  const welcome = page.getByRole('tab', { name: 'Welcome', exact: true });
  await expect(welcome).not.toHaveAttribute('aria-selected', 'true');

  await chip(1).click();
  await expect(welcome).toHaveAttribute('aria-selected', 'true');
});

test('asks before deleting a list with a card added just before', async ({
  page
}) => {
  await clickFileTreeCreateAction(page, 'New Kanban board');
  const draft = page.getByRole('textbox', { name: 'New note' });
  await draft.fill(`Board ${Date.now()}`);
  await draft.press('Enter');
  const cardEditor = await addCard(page);
  await page.keyboard.press('Escape');
  await expect(cardEditor).toBeHidden();

  const deleteFirstList = async () => {
    await page.getByRole('button', { name: 'List options' }).first().click();
    await page.getByRole('menuitem', { name: 'Delete list' }).click();
  };
  const lists = page.locator('[data-kanban-column-cards]');
  await expect(lists).toHaveCount(3);
  await deleteFirstList();
  const dialog = page.getByRole('alertdialog');
  await expect(dialog).toContainText('and its 1 card?');
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(lists).toHaveCount(3);
});

test('counts a card added since the board opened in the search', async ({
  page
}) => {
  await newBoard(page);
  await addCard(page);
  await page.keyboard.type('Buy milk');
  await page.keyboard.press('Escape');
  await expect(page.locator('.wx-card')).toContainText('Buy milk');

  await page.keyboard.press('Control+F');
  const search = page.getByPlaceholder('Search Kanban cards');
  await search.fill('milk');
  await expect(page.getByText('1/1', { exact: true })).toBeVisible();
  await search.fill('bread');
  await expect(page.getByText('0/1', { exact: true })).toBeVisible();
});

test('undo takes back a new card with its text and closes its editor', async ({
  page
}) => {
  await newBoard(page);
  const cardEditor = await addCard(page);
  const toolbar = page.getByRole('toolbar', { name: 'Kanban board toolbar' });
  const card = page.locator('.wx-card');
  // Right after the last key, one step for each letter and one for the card.
  await page.keyboard.type('Tea');
  for (let step = 0; step < 4; step++)
    await toolbar.getByRole('button', { name: 'Undo', exact: true }).click();
  await expect(card).toHaveCount(0);
  await expect(cardEditor).toBeHidden();

  for (let step = 0; step < 4; step++)
    await toolbar.getByRole('button', { name: 'Redo', exact: true }).click();
  await expect(card).toContainText('Tea');
});
