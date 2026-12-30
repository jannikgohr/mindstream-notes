import { expect, test, type Locator, type Page } from '@playwright/test';
import { readFile } from 'node:fs/promises';
import { boot } from './editor-helpers';
import {
  fileTreeCreateAction,
  openFileTreeCreateMore
} from './file-tree-toolbar';
import { treeItem } from './editor-helpers';
import { setTemplateFolder } from './template-sources';

/**
 * The plugin framework, driven through the browser-fallback SPA.
 *
 * Outside Tauri there is no backend discovery, so `loadPlugins()` registers the
 * bundled Wasm plugins, **Graph** (`com.mindstream.graph`), **Journal**
 * (`com.mindstream.journal`), **Templates**
 * (`com.mindstream.templates.core`) and **Typst** (`com.mindstream.typst`),
 * from their manifests, and the page runs their shipped components. That is enough to prove the whole frontend
 * integration the unit suites can only test in isolation:
 *
 *   - its `file-tree` toolbar contribution reaches the create bar
 *     (registry → `pluginToolbarButtons` → the file-explorer menu),
 *   - the plugins settings pane lists it with its manifest metadata
 *     (`PluginsOverview` + the settings category), and
 *   - toggling the plugin's enabled switch reactively adds/removes that
 *     contribution — the `enabled` flag flowing back out to every consumer.
 *
 * The Rust discovery/signing/run-script command layer is a separate (T3)
 * concern; the mock store stands in for it here.
 */

const NEW_FROM_TEMPLATE = 'New from template';

function toolbarTemplateButton(page: Page): Locator {
  return fileTreeCreateAction(page, NEW_FROM_TEMPLATE);
}

/** Rename a tree note through its context menu. */
async function renameNote(page: Page, from: string, to: string) {
  await treeItem(page, from).click({ button: 'right' });
  await page.getByRole('menuitem', { name: /^Rename/ }).click();
  // The inline field has no label of its own; it opens holding the title.
  const input = page
    .getByRole('group', { name: 'File tree' })
    .locator('input:focus');
  await expect(input).toHaveValue(from);
  await input.fill(to);
  await input.press('Enter');
  await expect(treeItem(page, to)).toBeVisible();
}

/** Open Settings and land on the Plugins category (its overview heading). */
async function openPluginsCategory(page: Page): Promise<Locator> {
  await page.getByRole('button', { name: 'Open settings' }).click();
  const dialog = page.getByRole('dialog');
  await expect(dialog).toBeVisible();
  // When a plugin is enabled the nav carries both the "Plugins" category and a
  // "Plugins" group header for its sub-entries; the category is the first.
  await dialog
    .getByRole('button', { name: 'Plugins', exact: true })
    .first()
    .click();
  await expect(dialog.getByRole('heading', { name: 'Plugins' })).toBeVisible();
  return dialog;
}

/** One plugin's row in the overview, named after the plugin. */
function pluginCard(dialog: Locator, name: string): Locator {
  return dialog.getByRole('group', { name, exact: true });
}

const ENABLE = { name: 'Enable in this vault' };

test.describe('plugin framework — bundled Templates plugin', () => {
  test('shows its toolbar action only while a template source has notes', async ({
    page
  }) => {
    await boot(page);
    await openFileTreeCreateMore(page);
    await expect(toolbarTemplateButton(page)).toBeHidden();
    await setTemplateFolder(page);
    await openFileTreeCreateMore(page);
    await expect(toolbarTemplateButton(page)).toBeVisible();
    await setTemplateFolder(page, null);
    await openFileTreeCreateMore(page);
    await expect(toolbarTemplateButton(page)).toBeHidden();
  });

  test('lists the plugin with its manifest metadata in settings', async ({
    page
  }) => {
    await boot(page);
    const card = pluginCard(await openPluginsCategory(page), 'Templates');

    // Unique strings from the manifest prove the overview card rendered.
    await expect(card.getByText('Version: 1.0.0')).toBeVisible();
    await expect(card.getByText('By Mindstream')).toBeVisible();
    await expect(
      card.getByText('Reusable templates from your own notes.')
    ).toBeVisible();
    await expect(card.getByRole('switch', ENABLE)).toBeChecked();
  });

  test('opening the plugin settings shows its contributed section', async ({
    page
  }) => {
    await boot(page);
    const dialog = await openPluginsCategory(page);

    await pluginCard(dialog, 'Templates')
      .getByRole('button', { name: 'Plugin settings' })
      .click();
    // The plugin contributes a "Template sources" section with a folder setting.
    await expect(dialog.getByText('Template folder')).toBeVisible();
    // The clicked button is gone, so focus moves to the new pane rather than
    // falling back to the search box.
    const pane = dialog.getByRole('region', { name: 'Templates' });
    await expect(pane).toBeFocused();

    // The page links to the plugin's other shortcuts without going back.
    await pane.getByRole('button', { name: 'View documentation' }).click();
    const docs = page.getByRole('dialog', { name: 'Templates' });
    await expect(docs).toBeVisible();
    await docs.getByRole('button', { name: 'Close' }).click();
    await expect(docs).toBeHidden();

    await pane.getByRole('button', { name: 'Permissions' }).click();
    await expect(
      page.getByText('Create notes from its templates')
    ).toBeVisible();
    await page.keyboard.press('Escape');

    // Templates publishes no commands; Graph does.
    await dialog.getByRole('button', { name: 'Graph', exact: true }).click();
    await dialog
      .getByRole('region', { name: 'Graph' })
      .getByRole('button', { name: 'Plugin hotkeys' })
      .click();
    await expect(
      dialog.getByRole('region', { name: 'Hotkeys', exact: true })
    ).toBeFocused();
  });

  test('a hotkeys link opens Hotkeys even when a search hides it', async ({
    page
  }) => {
    await boot(page);
    const dialog = await openPluginsCategory(page);
    const search = dialog.getByPlaceholder('Search settings…');
    // Matches only the Templates folder setting, so the rail lists Plugins
    // alone while the overview still offers its hotkeys links.
    await search.fill('Template folder');

    await dialog
      .getByRole('button', { name: 'Plugin hotkeys' })
      .first()
      .click();
    await expect(
      dialog.getByRole('region', { name: 'Hotkeys', exact: true })
    ).toBeFocused();
    await expect(search).toHaveValue('');
  });

  test('toggling the plugin adds/removes its toolbar contribution', async ({
    page
  }) => {
    await boot(page);
    await setTemplateFolder(page);
    const templateButton = toolbarTemplateButton(page);
    await openFileTreeCreateMore(page);
    await expect(templateButton).toBeVisible();

    // Disable → the contribution and the "Plugin settings" affordance vanish.
    const dialog = await openPluginsCategory(page);
    const card = pluginCard(dialog, 'Templates');
    await card.getByRole('switch', ENABLE).click();
    await expect(
      card.getByRole('button', { name: 'Plugin settings' })
    ).toBeHidden();
    await dialog.getByRole('button', { name: 'Close' }).click();
    await openFileTreeCreateMore(page);
    await expect(templateButton).toBeHidden();

    // Re-enable → the toolbar button comes back.
    const dialog2 = await openPluginsCategory(page);
    await pluginCard(dialog2, 'Templates').getByRole('switch', ENABLE).click();
    await dialog2.getByRole('button', { name: 'Close' }).click();
    await openFileTreeCreateMore(page);
    await expect(templateButton).toBeVisible();
  });

  // The page runs the same `plugin.wasm` the app runs in its backend.
  test('the folder menu lists template notes and creates a rendered copy', async ({
    page
  }) => {
    await boot(page);
    await treeItem(page, 'Personal').click();
    await renameNote(page, 'Ideas', 'Log {{date:YYYY}}');
    await setTemplateFolder(page);

    await treeItem(page, 'Work').click({ button: 'right' });
    const fromTemplate = page.getByRole('menuitem', {
      name: NEW_FROM_TEMPLATE,
      exact: true
    });
    await expect(fromTemplate).toHaveAttribute('aria-haspopup', 'menu');
    await fromTemplate.click();
    await page
      .getByRole('menu')
      .getByRole('menu')
      .getByRole('menuitem', { name: 'Log {{date:YYYY}}', exact: true })
      .click();

    // The copy opens with its title rendered and the template's body.
    const created = `Log ${new Date().getFullYear()}`;
    await expect(
      page.getByRole('tab', { name: created, exact: true })
    ).toHaveAttribute('aria-selected', 'true');
    await expect(
      page.getByRole('tabpanel', { name: created }).getByText('Backlinks panel')
    ).toBeVisible();
    await expect(
      page.getByRole('tabpanel', { name: created }).locator('.ProseMirror')
    ).toBeFocused();
  });

  test('the toolbar action opens the template menu and creates a note', async ({
    page
  }) => {
    await boot(page);
    await treeItem(page, 'Personal').click();
    await setTemplateFolder(page);
    await openFileTreeCreateMore(page);
    await toolbarTemplateButton(page).click();
    await page.getByRole('menuitem', { name: 'Ideas', exact: true }).click();
    await expect(treeItem(page, 'Ideas')).toHaveCount(2);
  });

  test('template sources survive a reload', async ({ page }) => {
    await boot(page);
    await setTemplateFolder(page);
    // The settings store writes localStorage shortly after a change.
    await expect
      .poll(() =>
        page.evaluate(() =>
          localStorage.getItem('notes-app:settings:v1:vault:default')
        )
      )
      .toContain('source-folder');
    await page.reload();
    await expect(treeItem(page, 'Welcome')).toBeVisible();
    await openFileTreeCreateMore(page);
    await expect(toolbarTemplateButton(page)).toBeVisible();
  });
});

test.describe('plugin framework — bundled Typst plugin', () => {
  test('stays enabled across a reload and edits documents as source', async ({
    page
  }) => {
    await boot(page);
    const toggle = pluginCard(
      await openPluginsCategory(page),
      'Typst'
    ).getByRole('switch', ENABLE);
    await expect(toggle).not.toBeChecked();
    await toggle.click();
    await expect(toggle).toBeChecked();
    await page.reload();
    await expect(treeItem(page, 'Welcome')).toBeVisible();

    await treeItem(page, 'Work').click({ button: 'right' });
    await page
      .getByRole('menuitem', { name: 'Typst document', exact: true })
      .click();
    await page.keyboard.type('Thesis');
    await page.keyboard.press('Enter');
    const panel = page.getByRole('tabpanel', { name: 'Thesis' });
    await expect(panel.getByText('= Thesis')).toBeVisible();
    // Enter led on to the end of the template's text.
    await expect(panel.locator('.cm-content')).toBeFocused();
    await page.keyboard.type(' First words.');
    await expect(
      panel.getByText('Start writing in Typst here. First words.')
    ).toBeVisible();
    // This suite builds without the browser's Typst compiler. There is no
    // binary to install either, so the editor does not ask for one.
    await expect(panel.getByText(/wasn't found on PATH/)).toHaveCount(0);

    // Only the export that needs no Typst compiler is offered, and the
    // plugin's component produces it.
    await treeItem(page, 'Thesis').click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Export', exact: true }).hover();
    const exports = page.getByRole('menu').last().getByRole('menuitem');
    await expect(exports).toHaveText(['Typst source']);
    const pending = page.waitForEvent('download');
    await exports.first().click();
    const download = await pending;
    expect(download.suggestedFilename()).toBe('Thesis.typ');
    expect(await readFile((await download.path())!, 'utf8')).toBe(
      '#set document(title: [Thesis])\n\n= Thesis\n\nStart writing in Typst here. First words.'
    );
  });
});

test.describe('plugin framework — bundled Journal plugin', () => {
  test("creates today's daily note from its calendar", async ({ page }) => {
    await boot(page);
    const journal = page
      .getByRole('navigation')
      .getByRole('button', { name: 'Journal', exact: true });
    await journal.click();
    const view = page.locator('[data-plugin-view]');
    const today = await page.evaluate(() => {
      const d = new Date();
      const pad = (n: number) => String(n).padStart(2, '0');
      return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
    });
    await expect(
      view.locator(`[data-bits-day][data-value="${today}"]`)
    ).toHaveAttribute('data-selected', '');

    const create = page.locator('button[aria-label="Create daily note"]');
    await create.click();
    await expect(
      page.getByRole('tab', { name: today, exact: true })
    ).toHaveAttribute('aria-selected', 'true');
    // The plugin redraws from the tree: the new note is listed and marked.
    await expect(
      view.getByRole('button', { name: today, exact: true })
    ).toBeVisible();

    // Clicking again opens the same note rather than a second one.
    await create.click();
    await page
      .getByRole('navigation')
      .getByRole('button', { name: 'Home' })
      .click();
    await expect(treeItem(page, today)).toHaveCount(1);
  });

  test("gives its note rows the file tree's menu and buttons, without moving", async ({
    page
  }) => {
    await boot(page);
    await page
      .getByRole('navigation')
      .getByRole('button', { name: 'Journal', exact: true })
      .click();
    const view = page.locator('[data-plugin-view]');
    const row = (title: string) =>
      view.getByRole('listitem').filter({
        has: page.getByRole('button', { name: title, exact: true })
      });

    // The vault's welcome note was written today, the day shown.
    await row('Welcome')
      .getByRole('button', { name: 'Welcome', exact: true })
      .click({ button: 'right' });
    const menu = page.getByRole('menu');
    await expect(menu.getByRole('menuitem', { name: 'Delete' })).toBeVisible();
    await expect(menu.getByRole('menuitem', { name: /^Move/ })).toHaveCount(0);
    await menu.getByRole('menuitem', { name: 'Rename…' }).click();
    const input = view.getByRole('textbox');
    await input.fill('Renamed');
    await input.press('Enter');

    const renamed = row('Renamed');
    await renamed.hover();
    const star = renamed.getByRole('button', { name: 'Add to favourites' });
    await star.click();
    await expect(
      renamed.getByRole('button', { name: 'Remove from favourites' })
    ).toHaveAttribute('aria-pressed', 'true');
    await renamed.getByRole('button', { name: 'Delete note' }).click();
    await expect(renamed).toHaveCount(0);

    // A click selects the row, and the file tree's keys act on it.
    const ideas = view.getByRole('button', { name: /^Ideas\b/ });
    await ideas.click();
    await page.keyboard.press('F2');
    await expect(view.getByRole('textbox')).toHaveValue('Ideas');
    await page.keyboard.press('Escape');
    // Once the calendar moves on, the keys leave the note it no longer shows.
    await ideas.click();
    const today = view.locator(
      `[data-bits-day][data-value="${await view.locator('[data-bits-day][data-selected]').getAttribute('data-value')}"]`
    );
    await view
      .locator('[data-bits-day]:not([data-selected]):not([data-disabled])')
      .first()
      .click();
    await expect(ideas).toHaveCount(0);
    await page.keyboard.press('Delete');
    await today.click();
    await ideas.click();
    await page.keyboard.press('Delete');
    await expect(ideas).toHaveCount(0);
  });

  test('selects a day on click and creates its note on double-click', async ({
    page
  }) => {
    await boot(page);
    await page
      .getByRole('navigation')
      .getByRole('button', { name: 'Journal', exact: true })
      .click();
    const view = page.locator('[data-plugin-view]');
    const { day, heading } = await page.evaluate(() => {
      const d = new Date();
      d.setDate(d.getDate() === 15 ? 16 : 15);
      const pad = (n: number) => String(n).padStart(2, '0');
      return {
        day: `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`,
        heading: d.toLocaleDateString('en', {
          weekday: 'long',
          month: 'long',
          day: 'numeric'
        })
      };
    });
    const cell = view.locator(`[data-bits-day][data-value="${day}"]`);

    // The view redraws only after an event's effect has run, so once the
    // heading names the day, a click that created its note would show it.
    await cell.click();
    await expect(view.getByText(heading, { exact: true })).toBeVisible();
    await expect(
      view.getByRole('button', { name: 'Create daily note', exact: true })
    ).toBeVisible();
    await expect(page.getByRole('tab', { name: day, exact: true })).toHaveCount(
      0
    );

    // A day outside the month can't be picked, so a double-click on it
    // sends nothing. Events run in order: once the next one has opened its
    // note, this one would have too.
    const outside = view.locator('[data-bits-day][data-outside-month]').first();
    const outsideDay = await outside.getAttribute('data-value');
    await outside.dispatchEvent('dblclick');

    await cell.dblclick();
    await expect(
      page.getByRole('tab', { name: day, exact: true })
    ).toHaveAttribute('aria-selected', 'true');
    await expect(
      page.getByRole('tab', { name: outsideDay!, exact: true })
    ).toHaveCount(0);
  });
});
