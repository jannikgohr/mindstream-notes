import { expect, test } from '@playwright/test';

/**
 * Drives the search dialog end to end. The query runs through the same
 * scoring/snippet pipeline (search-matcher.ts) that the unit tests cover,
 * but here it's exercised through the real dialog component, the keyboard
 * affordances, and the live mock store.
 */

test.beforeEach(async ({ page }) => {
  await page.goto('/');
  await expect(
    page.getByRole('button', { name: 'Welcome', exact: true })
  ).toBeVisible();
});

test('finds a seeded note by a title term and opens it', async ({ page }) => {
  await page.getByRole('button', { name: 'Search notes' }).click();

  const input = page.getByPlaceholder('Search notes');
  await expect(input).toBeVisible();
  await input.fill('Sprint');

  // The snippet preview surfaces the matching note's body.
  await expect(page.getByText('Sprint planning').first()).toBeVisible();

  // Enter opens the highlighted result and closes the dialog.
  await input.press('Enter');
  await expect(page.getByPlaceholder('Search notes')).toBeHidden();
});

test('shows nothing for a query with no matches', async ({ page }) => {
  await page.getByRole('button', { name: 'Search notes' }).click();
  const input = page.getByPlaceholder('Search notes');
  await input.fill('zzzznomatchzzzz');
  // Before any results arrive, Enter must not open a recent note instead.
  await input.press('Enter');
  await expect(input).toBeVisible();

  // No result row should mention any of the seeded note titles.
  await expect(page.getByText('Sprint planning')).toHaveCount(0);
  await expect(page.getByText('Ideas', { exact: true })).toHaveCount(0);
});

test('closes the search dialog with Escape', async ({ page }) => {
  await page.getByRole('button', { name: 'Search notes' }).click();
  const input = page.getByPlaceholder('Search notes');
  await expect(input).toBeVisible();
  await input.press('Escape');
  await expect(page.getByPlaceholder('Search notes')).toBeHidden();
});

test('lists recent notes before typing and narrows them with filters', async ({
  page
}) => {
  await page.getByRole('button', { name: 'Search notes' }).click();
  const dialog = page.getByRole('dialog');

  await expect(dialog.getByText('Recent notes')).toBeVisible();
  await expect(dialog.getByText('Sprint planning')).toBeVisible();

  // No seeded note is a favourite.
  await dialog.getByRole('button', { name: 'Filters', exact: true }).click();
  await dialog.getByRole('button', { name: 'Favourites', exact: true }).click();
  await expect(dialog.getByText('No notes match these filters.')).toBeVisible();
  await expect(
    dialog.getByRole('textbox', { name: 'Search notes' })
  ).toBeFocused();

  // One in the filter panel, one under the message.
  await dialog.getByRole('button', { name: 'Clear filters' }).last().click();
  await expect(dialog.getByText('Sprint planning')).toBeVisible();
});

test('completes type: words with Tab and removes the pill with Backspace', async ({
  page
}) => {
  await page.getByRole('button', { name: 'Search notes' }).click();
  const dialog = page.getByRole('dialog');
  const input = dialog.getByRole('textbox', { name: 'Search notes' });

  await input.pressSequentially('ty');
  await input.press('Tab');
  await expect(input).toHaveValue('type:');
  await expect(dialog.getByText('Note types')).toBeVisible();

  await input.press('Tab');
  await expect(input).toHaveValue('');
  const pill = dialog.getByRole('button', { name: 'Remove filter Text' });
  await expect(pill).toBeVisible();
  await expect(dialog.getByText('Sprint planning')).toBeVisible();

  await input.press('Backspace');
  await expect(pill).toHaveCount(0);

  // The toolbar opens search through the store; it must still open clean.
  await input.pressSequentially('ty');
  await input.press('Tab');
  await input.press('Tab');
  await input.pressSequentially('Sprint');
  await input.press('Escape');
  await expect(dialog).toBeHidden();
  await page.getByRole('button', { name: 'Search notes' }).click();
  await expect(input).toHaveValue('');
  await expect(pill).toHaveCount(0);
  await expect(dialog.getByText('Recent notes')).toBeVisible();
});

test('clears a command search that finds nothing, from the keyboard', async ({
  page
}) => {
  await page.getByRole('button', { name: 'Command palette' }).click();
  const input = page.getByRole('textbox', { name: 'Command palette' });
  await input.fill('zebra');
  await expect(page.getByText('No commands match “zebra”.')).toBeVisible();

  await page.getByRole('button', { name: 'Clear search' }).focus();
  await page.keyboard.press('Enter');
  await expect(input).toHaveValue('');
  await expect(input).toBeFocused();
});
