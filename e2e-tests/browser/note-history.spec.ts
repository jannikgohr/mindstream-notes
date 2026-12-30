import { expect, test, type Locator, type Page } from '@playwright/test';
import { boot, fileTree, listItemSettled } from './editor-helpers';
import { openDetailsPanel } from './details-panel';

/**
 * Browser-fallback (T2) coverage for the note-history sidebar section.
 *
 * The in-memory mock store implements the capture / list / restore APIs, and
 * the Milkdown editor registers its live document with the history bridge, so
 * the whole sidebar journey runs without Tauri, SQLite, or a backend: a
 * baseline capture on open, an edited version after typing, and the restore +
 * one-click Undo affordance.
 *
 * The *durability* of these versions — surviving a real app restart, through
 * the Rust history table and SQLite — is deliberately a T3 (tauri-driver)
 * concern; see docs/internal/e2e/flows.md. This file proves the UI wiring only.
 */

/** Open the seeded markdown note "Ideas" (under Personal) in the editor. */
async function openIdeas(page: Page) {
  await page.getByRole('button', { name: 'Personal', exact: true }).click();
  await fileTree(page)
    .getByRole('button', { name: 'Ideas', exact: true })
    .click();
  await openDetailsPanel(page);
  // The editor mounted and the metadata panel reflects the markdown note.
  await expect(page.getByText('Markdown note')).toBeVisible();
}

/** The live Milkdown (ProseMirror) contenteditable surface. */
function editor(page: Page): Locator {
  return page.locator('.ProseMirror').first();
}

async function typeInEditor(page: Page, text: string) {
  const ed = editor(page);
  await ed.click();
  await page.keyboard.type(text);
}

/** History section "Refresh history" button — snapshots the live doc, re-lists. */
async function refreshHistory(page: Page) {
  await page.getByRole('button', { name: 'Refresh history' }).click();
}

test.beforeEach(async ({ page }) => {
  await boot(page);
});

test('captures a baseline "created" version when a note opens', async ({
  page
}) => {
  await openIdeas(page);

  // Opening a markdown note snapshots a baseline; the first version for a note
  // is promoted to a "Note created" entry.
  await expect(page.getByText('Note created')).toBeVisible();
});

test('records an edited version after typing and refreshing', async ({
  page
}) => {
  await openIdeas(page);
  await expect(page.getByText('Note created')).toBeVisible();

  await typeInEditor(page, ' extra words that make a brand new version');
  await refreshHistory(page);

  // The changed content produces a fresh, non-deduped "Edited" entry on top of
  // the baseline.
  await expect(page.getByText('Edited', { exact: true }).first()).toBeVisible();
});

test('restores an earlier version and offers a one-click undo', async ({
  page
}) => {
  await openIdeas(page);
  await expect(page.getByText('Note created')).toBeVisible();

  // Make the live content differ from the baseline so a restore is meaningful.
  await typeInEditor(page, ' a clearly different body for the restore test');
  await refreshHistory(page);
  await expect(page.getByText('Edited', { exact: true }).first()).toBeVisible();

  // Open the baseline version; desktop markdown shows it in the compare modal.
  await page.getByRole('button', { name: /Note created/ }).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByRole('button', { name: 'Restore this version' }).click();

  // The restore lands and the (sidebar-scoped) Undo affordance appears.
  const banner = page.getByRole('status').filter({
    hasText: 'Restored to an earlier version.'
  });
  await expect(banner).toBeVisible();
  const undo = banner.getByRole('button', { name: 'Undo' });
  await expect(undo).toBeEnabled();

  await undo.click();
  await expect(page.getByText('Restored to an earlier version.')).toHaveCount(
    0
  );
  await expect(page.getByText('Edited', { exact: true })).toHaveCount(1);
});

test('marks a ticked task and a changed code block as a whole', async ({
  page
}) => {
  await openIdeas(page);
  const edited = page.getByRole('button', { name: /^Edited/ });
  const task = editor(page).locator('.label.unchecked');
  await editor(page).getByText('Try a graph view').click();
  await page.keyboard.press('End');
  await page.keyboard.press('Enter');
  await listItemSettled(page);
  await page.keyboard.type('[ ] ');
  await expect(task).toBeVisible();
  await page.keyboard.type('Buy milk');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Enter');
  await listItemSettled(page);
  await page.keyboard.type('```js ');
  await expect(editor(page).locator('.cm-content')).toBeFocused();
  await page.keyboard.type('let speed = 1');
  await refreshHistory(page);
  await expect(edited).toHaveCount(1);

  await editor(page).locator('.cm-content').click();
  await page.keyboard.press('End');
  await page.keyboard.type('5');
  await task.click();
  await refreshHistory(page);
  await expect(edited).toHaveCount(2);
  await edited.last().click();

  const compare = page.getByRole('dialog').locator('.milkdown-diff');
  await expect(compare.locator('.diff-del-task .label.checked')).toBeVisible();
  await expect(compare.locator('.milkdown-code-block')).toHaveClass(
    /diff-del-block/
  );
  const added = compare.locator('.diff-ins');
  await expect(added.filter({ hasText: 'Buy milk' })).toBeVisible();
  await expect(added.getByRole('checkbox')).not.toBeChecked();
  await expect(added.locator('code')).toHaveText('let speed = 1');
});
