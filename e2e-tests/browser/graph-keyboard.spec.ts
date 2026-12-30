/** The graph without a pointer: reach a node, hear its name, open it. */
import { expect, test } from '@playwright/test';
import { boot, createRootNote, treeItem } from './editor-helpers';

test('opens a linked note from the local graph by keyboard', async ({
  page
}) => {
  await boot(page);
  await createRootNote(page, 'Harbour');
  await createRootNote(page, 'Lighthouse');
  await page.locator('.ProseMirror').first().click();
  await page.keyboard.type('Next to [[Harbour');
  await page.getByRole('option', { name: /Harbour/ }).click();
  // Leaving the note saves its link, which the graph reads at the next switch.
  await createRootNote(page, 'Pier');
  await treeItem(page, 'Harbour').click();

  await page.getByRole('button', { name: 'Local graph', exact: true }).focus();
  await page.keyboard.press('Enter');
  const graph = page.getByRole('application', {
    name: 'Graph of linked notes'
  });
  await expect(page.locator('[data-graph-nodes="2"]')).toBeVisible();
  while (!(await graph.evaluate((el) => el === document.activeElement)))
    await page.keyboard.press('Tab');

  // Around the open note there is one other node, one of the arrows away.
  const spoken = page.locator('[data-graph-nodes] [aria-live]');
  await expect(spoken).toHaveText('Harbour, 1 link');
  for (const arrow of ['Left', 'Up', 'Right', 'Down']) {
    await page.keyboard.press(`Arrow${arrow}`);
    if ((await spoken.textContent()) !== 'Harbour, 1 link') break;
  }
  await expect(spoken).toHaveText('Lighthouse, 1 link');
  await page.keyboard.press('Enter');
  await expect(
    page.getByRole('tab', { name: 'Lighthouse' }).first()
  ).toHaveAttribute('aria-selected', 'true');

  // The app's shortcuts reach past the graph, which keeps its place.
  await expect(graph).toBeFocused();
  await page.keyboard.press('Control+Shift+F');
  await expect(page.getByPlaceholder('Search notes')).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(graph).toBeFocused();
  await expect(spoken).toHaveText('Lighthouse, 1 link');

  await page.keyboard.press('Escape');
  await expect(graph).not.toBeFocused();
  await expect(spoken).toBeEmpty();
});
