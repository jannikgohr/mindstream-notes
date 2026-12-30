import type { Page } from '@playwright/test';
import { test, expect } from './fixtures';
import { clickFileTreeCreateAction } from '../browser/file-tree-toolbar';

// Several vaults on one origin, each in real OPFS SQLite with its own lock.
// Every switch loads the page again, and deleting waits out a countdown.
test.describe.configure({ timeout: 90_000 });

function tree(page: Page) {
  return page.getByRole('group', { name: 'File tree' });
}

function note(page: Page, title: string) {
  return tree(page).getByRole('button', { name: title, exact: true });
}

async function open(page: Page, path = '/') {
  await page.goto(path);
  if (test.info().project.name === 'webkit') {
    test.skip(
      !(await page.evaluate(
        () => typeof navigator.storage?.getDirectory === 'function'
      )),
      'This WebKit build has no OPFS API'
    );
  }
  await expect(tree(page)).toBeVisible({ timeout: 20_000 });
}

async function createNote(page: Page, title: string) {
  await clickFileTreeCreateAction(page, 'New note');
  // An empty vault opens an untitled note instead of naming it in the tree.
  const draft = page
    .getByRole('textbox', { name: 'New note', exact: true })
    .or(page.getByRole('textbox', { name: 'Note title', exact: true }))
    .first();
  await draft.fill(title);
  await draft.press('Enter');
  await expect(note(page, title)).toBeVisible();
}

/** The open vault menu, one vault's row in it, and that row's menu. */
async function vaultMenu(page: Page) {
  await page
    .getByRole('button', { name: 'Switch vault', exact: true })
    .first()
    .click();
  // Exact: the header also shows "Checking open vaults..." until the first
  // check of other tabs returns.
  const menu = page
    .locator('.vault-switcher:visible')
    .getByText('Vaults', { exact: true });
  await expect(menu).toBeVisible();
  return {
    row: (name: string) =>
      page
        .locator('.vault-switcher:visible div.flex.items-center.rounded-sm')
        .filter({ hasText: name }),
    rowMenu: async (name: string) => {
      await page
        .getByRole('button', { name: `Vault actions: ${name}`, exact: true })
        .click();
      return page.getByRole('menu');
    }
  };
}

function picker(page: Page) {
  return page.getByRole('heading', { name: 'Choose a vault' });
}

function tile(page: Page, name: string) {
  return page
    .getByRole('button')
    .filter({ has: page.getByText(name, { exact: true }) });
}

function currentVault(page: Page) {
  return page
    .getByRole('button', { name: 'Switch vault', exact: true })
    .first();
}

/** Opening another vault loads the page, which takes a while in Firefox. */
async function expectVault(page: Page, name: string) {
  await expect(currentVault(page)).toContainText(name, { timeout: 20_000 });
}

async function createVault(page: Page, name: string) {
  await vaultMenu(page);
  await page.getByText('Create vault', { exact: true }).click();
  await page.getByPlaceholder('Vault name').fill(name);
  await page.getByRole('button', { name: 'Create', exact: true }).click();
  await expectVault(page, name);
}

function vaultParam(page: Page) {
  return new URL(page.url()).searchParams.get('vault');
}

test('a single-vault origin keeps its notes and settings in its first vault', async ({
  page
}) => {
  // The first start of this build on an origin is exactly that of the build
  // before vaults: no list, the same storage, the same keys.
  await open(page);
  await expect(note(page, 'Welcome')).toBeVisible({ timeout: 20_000 });
  await createNote(page, 'From before vaults');
  // One vault, so the title stays as it was.
  await expect(page).toHaveTitle('Mindstream Notes');
  expect(
    await page.evaluate(() =>
      localStorage.getItem('mindstream:browser-vaults:v1')
    )
  ).toBeNull();
  await expect.poll(() => vaultParam(page)).toBe('default');
  expect(
    await page.evaluate(async () => {
      const root = await navigator.storage.getDirectory();
      const names: string[] = [];
      for await (const name of (
        root as unknown as { keys(): AsyncIterable<string> }
      ).keys())
        names.push(name);
      return names;
    })
  ).toContain('.mindstream-browser-vault');

  // Adding a vault lists the first one as it was.
  await vaultMenu(page);
  await page.getByText('Create vault', { exact: true }).click();
  await page.getByPlaceholder('Vault name').fill('Work');
  await page.getByRole('button', { name: 'Create', exact: true }).click();
  await expectVault(page, 'Work');
  await expect(note(page, 'From before vaults')).toHaveCount(0);
  await expect(page).toHaveTitle('Work – Mindstream Notes');

  await page.goto('/');
  // A tab without a vault in its URL opens the vault used last.
  await expectVault(page, 'Work');
  await (await vaultMenu(page))
    .row('Default')
    .getByRole('button')
    .first()
    .click();
  await expectVault(page, 'Default');
  await expect(note(page, 'From before vaults')).toBeVisible();
  await expect(note(page, 'Welcome')).toBeVisible();
});

test('two tabs own two vaults at once, and each keeps its own notes', async ({
  page,
  context
}) => {
  await open(page);
  await vaultMenu(page);
  await page.getByText('Create vault', { exact: true }).click();
  await page.getByPlaceholder('Vault name').fill('Work');
  await page.getByRole('button', { name: 'Create', exact: true }).click();
  await expectVault(page, 'Work');
  // A vault the user creates starts empty, as in the released app.
  await expect(note(page, 'Welcome')).toHaveCount(0);
  const work = vaultParam(page)!;
  expect(work).not.toBe('default');
  await createNote(page, 'Work plan');

  // The first vault opens in a new tab while this one keeps Work.
  const menu = await vaultMenu(page);
  // This tab's own vault is checked and offers no way to open it again.
  await expect(menu.row('Work')).not.toContainText('Open');
  const own = await menu.rowMenu('Work');
  await expect(own.getByRole('menuitem')).toHaveText(['Rename vault']);
  await page.keyboard.press('Escape');
  await expect(own).toHaveCount(0);
  const opened = context.waitForEvent('page');
  await (await menu.rowMenu('Default'))
    .getByRole('menuitem', { name: 'Open in new tab' })
    .click();
  const other = await opened;
  await expect(tree(other)).toBeVisible({ timeout: 20_000 });
  await expectVault(other, 'Default');
  await expect(note(other, 'Welcome')).toBeVisible();
  await expect(note(other, 'Work plan')).toHaveCount(0);
  await createNote(other, 'Home list');

  // Both tabs keep writing to their own vault.
  await createNote(page, 'Work follow-up');
  await page.reload();
  await expectVault(page, 'Work');
  await expect(note(page, 'Work follow-up')).toBeVisible();
  await expect(note(page, 'Home list')).toHaveCount(0);
  await other.reload();
  await expect(note(other, 'Home list')).toBeVisible();
  await expect(note(other, 'Work plan')).toHaveCount(0);

  // A row's card shows what Work's tab last wrote about it; the card of the
  // tab's own vault counts its notes as they are.
  await page.waitForFunction(
    (key) => localStorage.getItem(key)?.includes('"notes":2'),
    `notes-app:vault-summary:v1:vault:${work}`
  );
  const cards = await vaultMenu(other);
  await cards.row('Work').hover();
  await expect(other.getByRole('tooltip')).toContainText('Work');
  await expect(other.getByRole('tooltip')).toContainText('2 notes');
  await expect(other.getByRole('tooltip')).toContainText('Local only');
  await cards.row('Default').hover();
  await expect(other.getByRole('tooltip')).toContainText(/\d+ notes/);
  await other.keyboard.press('Escape');

  // A rename in one tab reaches the tab that owns the vault.
  const fromOther = await vaultMenu(other);
  await (await fromOther.rowMenu('Work'))
    .getByRole('menuitem', { name: 'Rename vault' })
    .click();
  const field = other.locator('.vault-switcher:visible input');
  await field.fill('Office');
  await field.press('Enter');
  await expect(page).toHaveTitle('Office – Mindstream Notes');
  await expect(currentVault(page)).toContainText('Office');

  // A vault another tab owns can't be taken over or deleted from here.
  await expect(fromOther.row('Office')).toContainText('Open');
  const office = await fromOther.rowMenu('Office');
  await expect(office.getByRole('menuitem')).toHaveText(['Rename vault']);
  await other.keyboard.press('Escape');
  await fromOther.row('Office').getByRole('button').first().click();
  await expect(other.getByText(/is open in another tab/)).toBeVisible();
});

test('vaults can be switched, renamed and deleted, across reloads', async ({
  page
}) => {
  await open(page);
  await vaultMenu(page);
  await page.getByText('Create vault', { exact: true }).click();
  await page.getByPlaceholder('Vault name').fill('Scratch');
  await page.getByRole('button', { name: 'Create', exact: true }).click();
  await expectVault(page, 'Scratch');
  const scratch = vaultParam(page)!;
  await createNote(page, 'Scratch note');
  // Per-vault state: Scratch's layout and plugin switches stay its own.
  await page.evaluate(() =>
    localStorage.setItem(
      'notes-app:browser-plugins-enabled:v1:vault:' +
        new URL(location.href).searchParams.get('vault'),
      '{"typst":true}'
    )
  );

  // Rename it, then switch this tab back to the first vault.
  let menu = await vaultMenu(page);
  await (await menu.rowMenu('Scratch'))
    .getByRole('menuitem', { name: 'Rename vault' })
    .click();
  const field = page.locator('.vault-switcher:visible input');
  await field.fill('Drafts');
  await field.press('Enter');
  await expect(menu.row('Drafts')).toBeVisible();
  await expect(page).toHaveTitle('Drafts – Mindstream Notes');
  await page.reload();
  await expectVault(page, 'Drafts');
  menu = await vaultMenu(page);
  await (await menu.rowMenu('Default'))
    .getByRole('menuitem', { name: 'Open in this tab' })
    .click();
  await expectVault(page, 'Default');
  await expect(note(page, 'Scratch note')).toHaveCount(0);

  // Delete it from here: its database, drafts and keys go with it.
  menu = await vaultMenu(page);
  await (await menu.rowMenu('Drafts'))
    .getByRole('menuitem', { name: 'Delete vault' })
    .click();
  await page
    .getByRole('alertdialog')
    .getByRole('button', { name: 'Delete', exact: true })
    .click();
  await expect(menu.row('Drafts')).toHaveCount(0);
  const left = (id: string) =>
    page.evaluate(async (id) => {
      const root = await navigator.storage.getDirectory();
      const names: string[] = [];
      for await (const name of (
        root as unknown as { keys(): AsyncIterable<string> }
      ).keys())
        names.push(name);
      return {
        directory: names.includes(`.mindstream-browser-vault-${id}`),
        keys: Object.keys(localStorage).filter((key) => key.includes(id))
      };
    }, id);
  await expect
    .poll(() => left(scratch))
    .toEqual({ directory: false, keys: [] });
  await page.reload();
  await expectVault(page, 'Default');
  await expect(note(page, 'Welcome')).toBeVisible();
  expect(await left(scratch)).toEqual({ directory: false, keys: [] });

  // A tab whose URL names the deleted vault asks which vault to open, and
  // can create one there.
  await page.goto(`/?vault=${scratch}`);
  await expect(picker(page)).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText(/no longer exists/)).toBeVisible();
  await expect(tree(page)).toHaveCount(0);
  await page.getByRole('button', { name: 'Create vault' }).click();
  await page.getByRole('textbox', { name: 'Vault name' }).fill('Fresh');
  await page.getByRole('button', { name: 'Create', exact: true }).click();
  await expectVault(page, 'Fresh');
  await expect(note(page, 'Welcome')).toHaveCount(0);
  expect(vaultParam(page)).not.toBe('default');
  await expect((await vaultMenu(page)).row('Fresh')).toBeVisible();
});

test('a tab whose vault another tab owns chooses one in the picker', async ({
  page,
  context
}) => {
  await open(page);
  await vaultMenu(page);
  await page.getByText('Create vault', { exact: true }).click();
  await page.getByPlaceholder('Vault name').fill('Work');
  await page.getByRole('button', { name: 'Create', exact: true }).click();
  await expectVault(page, 'Work');

  // A new tab opens the vault used last, which this tab owns.
  const other = await context.newPage();
  await other.goto('/');
  await expect(picker(other)).toBeVisible({ timeout: 20_000 });
  await expect(other).toHaveTitle('Choose a vault – Mindstream Notes');
  await expect(
    other.getByText('“Work” is open in another tab', { exact: false })
  ).toBeVisible();
  await expect(tile(other, 'Work')).toContainText('Open in another tab');
  await expect(tile(other, 'Default')).not.toContainText('Open in another tab');
  await tile(other, 'Work').click();
  await expect(other.getByRole('alert')).toContainText(
    '“Work” is open in another tab. Switch to that tab to use it.'
  );

  // A reload keeps its own vault rather than seeing itself as another tab.
  await page.reload();
  await expectVault(page, 'Work');
  await expect(picker(page)).toHaveCount(0);
  // The picker's tab never asked for Work, so it didn't take it meanwhile.
  await expect(note(page, 'Welcome')).toHaveCount(0);
  await expect(picker(other)).toBeVisible();

  await tile(other, 'Default').click();
  await expectVault(other, 'Default');
  await expect(note(other, 'Welcome')).toBeVisible();
  expect(vaultParam(other)).toBe('default');

  // Once the owner closes, the picker in a third tab opens Work too, and an
  // invite link the tab was opened with goes along, as native keeps it.
  await other.close();
  const third = await context.newPage();
  const invite = `${new URL(page.url()).origin}/join/picker-proof#${'a'.repeat(43)}`;
  await third.goto(
    `/?vault=${vaultParam(page)}#${new URLSearchParams({ join: invite })}`
  );
  await expect(tile(third, 'Work')).toContainText('Open in another tab', {
    timeout: 20_000
  });
  await page.close();
  await expect(tile(third, 'Work')).not.toContainText('Open in another tab');
  await expect(third.getByText(/Choose a vault to open/)).toBeVisible();
  await tile(third, 'Work').click();
  await expectVault(third, 'Work');
  const dialog = third.getByRole('dialog', { name: 'Join a shared folder' });
  await expect(dialog.getByLabel('Invite link')).toHaveValue(invite);
  await expect(third).not.toHaveURL(/#join=/);
});

test('a tab waiting for a vault to come free says so', async ({
  page,
  context
}) => {
  await open(page);
  const other = await context.newPage();
  // The wait normally ends after a moment. Here it lasts until the vault is
  // free, so the page can be looked at meanwhile.
  await other.addInitScript(() => {
    AbortSignal.timeout = () => new AbortController().signal;
  });
  await other.goto('/');
  await expect(other.getByRole('status')).toHaveText('Checking open vaults...');
  await page.close();
  await expect(tree(other)).toBeVisible({ timeout: 20_000 });
});

/**
 * Opening a vault takes the vault list's lock. From its turn `from` at that
 * lock, this tab first waits for the gate that `closeGate` holds.
 */
function gateListLock(page: Page, from: number) {
  return page.addInitScript((from) => {
    const request = navigator.locks.request.bind(navigator.locks) as (
      ...args: unknown[]
    ) => Promise<unknown>;
    const gate = { from };
    Object.assign(window, { gate });
    let turns = 0;
    navigator.locks.request = (async (...args: unknown[]) => {
      if (args[0] === 'mindstream:browser-vaults:index' && ++turns >= gate.from)
        await request('test:gate', { mode: 'shared' }, () => {});
      return request(...args);
    }) as typeof navigator.locks.request;
  }, from);
}

async function closeGate(page: Page) {
  await page.evaluate(
    () =>
      new Promise<void>((closed) => {
        void navigator.locks.request(
          'test:gate',
          () =>
            new Promise<void>((openGate) => {
              Object.assign(window, { openGate });
              closed();
            })
        );
      })
  );
  return {
    waiting: (tabs: number) =>
      expect
        .poll(() =>
          page.evaluate(async () => {
            const { pending = [] } = await navigator.locks.query();
            return new Set(
              pending
                .filter((lock) => lock.name === 'test:gate')
                .map((lock) => lock.clientId)
            ).size;
          })
        )
        .toBe(tabs),
    open: () =>
      page.evaluate(() =>
        (window as unknown as { openGate: () => void }).openGate()
      )
  };
}

test('of two tabs starting at once, the one that loses the vault shows the picker', async ({
  page,
  context
}) => {
  await open(page);
  await createVault(page, 'Work');
  // Away from the app, so nothing owns the vault.
  await page.goto('/THIRD-PARTY-NOTICES.txt');

  // Both tabs find the vault free, and only then does either open it.
  const gate = await closeGate(page);
  const tabs = [await context.newPage(), await context.newPage()];
  for (const tab of tabs) await gateListLock(tab, 2);
  await Promise.all(tabs.map((tab) => tab.goto('/')));
  await gate.waiting(2);
  await gate.open();

  const shown = async (tab: Page) =>
    (await picker(tab).isVisible())
      ? 'picker'
      : (await tab.getByText('The database is open in').isVisible())
        ? 'busy'
        : (await tree(tab).isVisible())
          ? 'app'
          : 'loading';
  await expect
    .poll(async () => (await Promise.all(tabs.map(shown))).sort(), {
      timeout: 20_000
    })
    .toEqual(['app', 'picker']);
  const loser = tabs[(await shown(tabs[0])) === 'picker' ? 0 : 1];
  await expect(
    loser.getByText('“Work” is open in another tab', { exact: false })
  ).toBeVisible();
});

test('a tab whose vault another tab deleted shows the picker', async ({
  page,
  context
}) => {
  await gateListLock(page, Infinity);
  await page.addInitScript(() => {
    const workers: Worker[] = [];
    Object.assign(window, { workers });
    window.Worker = class extends Worker {
      constructor(...args: ConstructorParameters<typeof Worker>) {
        super(...args);
        workers.push(this);
      }
    };
  });
  await open(page);
  await createVault(page, 'Work');
  const other = await context.newPage();
  await other.goto('/?vault=default');
  await expectVault(other, 'Default');

  // The browser stops this tab's storage worker, and another tab deletes the
  // vault before this one has opened it again.
  const gate = await closeGate(other);
  await page.evaluate(() => {
    const { gate, workers } = window as unknown as {
      gate: { from: number };
      workers: Worker[];
    };
    gate.from = 0;
    for (const worker of workers)
      worker.dispatchEvent(new ErrorEvent('error', { message: 'stopped' }));
  });
  const menu = await vaultMenu(other);
  await (await menu.rowMenu('Work'))
    .getByRole('menuitem', { name: 'Delete vault' })
    .click();
  await other
    .getByRole('alertdialog')
    .getByRole('button', { name: 'Delete', exact: true })
    .click();
  await expect(menu.row('Work')).toHaveCount(0);

  await clickFileTreeCreateAction(page, 'New note');
  await gate.waiting(1);
  await gate.open();
  await expect(picker(page)).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText(/no longer exists/)).toBeVisible();
  await expect(tile(page, 'Default')).toContainText('Open in another tab');
});

test('a vault whose new tab the browser blocks can open in this tab', async ({
  page
}) => {
  await page.addInitScript(() => {
    window.open = () => null;
  });
  await open(page);
  await createVault(page, 'Work');
  await (await (await vaultMenu(page)).rowMenu('Default'))
    .getByRole('menuitem', { name: 'Open in new tab' })
    .click();
  const dialog = page.getByRole('alertdialog');
  await expect(dialog).toContainText('blocked the new tab');
  await dialog.getByRole('button', { name: 'Open in this tab' }).click();
  await expectVault(page, 'Default');
});

test("a tab on another vault follows this tab's language", async ({
  page,
  context
}) => {
  await open(page);
  await vaultMenu(page);
  await page.getByText('Create vault', { exact: true }).click();
  await page.getByPlaceholder('Vault name').fill('Work');
  await page.getByRole('button', { name: 'Create', exact: true }).click();
  await expectVault(page, 'Work');
  const opened = context.waitForEvent('page');
  await (await (await vaultMenu(page)).rowMenu('Default'))
    .getByRole('menuitem', { name: 'Open in new tab' })
    .click();
  const other = await opened;
  await expectVault(other, 'Default');

  await other.getByRole('button', { name: 'Settings' }).first().click();
  await other.getByRole('button', { name: 'Language', exact: true }).click();
  await other.getByRole('button', { name: 'Display language' }).click();
  await other.getByRole('option', { name: 'Deutsch' }).click();
  await expect(other.getByRole('group', { name: 'Dateibaum' })).toBeVisible();

  // The tab on Work changes language without a reload.
  await expect(page.getByRole('group', { name: 'Dateibaum' })).toBeVisible();
});

test('a damaged vault list is repaired from what is stored', async ({
  page
}) => {
  await open(page);
  await vaultMenu(page);
  await page.getByText('Create vault', { exact: true }).click();
  await page.getByPlaceholder('Vault name').fill('Work');
  await page.getByRole('button', { name: 'Create', exact: true }).click();
  await expectVault(page, 'Work');
  const work = vaultParam(page)!;
  await createNote(page, 'Work plan');
  await (await (await vaultMenu(page)).rowMenu('Default'))
    .getByRole('menuitem', { name: 'Open in this tab' })
    .click();
  await expectVault(page, 'Default');

  // The list loses Work's entry and gains ones nothing can read, and a
  // deleted vault left its keys behind.
  await page.evaluate(() => {
    localStorage.setItem(
      'mindstream:browser-vaults:v1',
      JSON.stringify({
        last: 'default',
        vaults: [
          { id: 'default', name: 'Default', created_at: '' },
          42,
          { id: '../x' }
        ]
      })
    );
    localStorage.setItem('notes-app:settings:v1:vault:gone', '{}');
  });
  await page.reload();
  // The app loads once the list is in line.
  await expectVault(page, 'Default');
  expect(
    await page.evaluate(() =>
      localStorage.getItem('notes-app:settings:v1:vault:gone')
    )
  ).toBeNull();

  // Work is listed again under its name, with its notes.
  await (await (await vaultMenu(page)).rowMenu('Work'))
    .getByRole('menuitem', { name: 'Open in this tab' })
    .click();
  await expectVault(page, 'Work');
  await expect(note(page, 'Work plan')).toBeVisible();

  // A bookmark to it opens it even when the list has just lost it.
  await page.evaluate(() =>
    localStorage.setItem('mindstream:browser-vaults:v1', '{"last":')
  );
  await page.goto(`/?vault=${work}`);
  await expectVault(page, 'Work');
  await expect(note(page, 'Work plan')).toBeVisible();
});

test.describe('on a phone', () => {
  test.use({
    userAgent:
      'Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 ' +
      '(KHTML, like Gecko) Chrome/126.0.0.0 Mobile Safari/537.36',
    viewport: { width: 412, height: 915 },
    hasTouch: true
  });

  async function sheet(page: Page) {
    await page
      .getByRole('button', { name: 'Switch vault', exact: true })
      .click();
    const dialog = page.getByRole('dialog', { name: 'Vaults' });
    await expect(dialog).toBeVisible();
    return {
      dialog,
      row: (name: string) => dialog.getByRole('button', { name, exact: true }),
      panel: (name: string) => dialog.getByRole('region', { name })
    };
  }

  test('a tapped vault shows its details and actions under the list', async ({
    page
  }) => {
    await page.goto('/');
    await expect(
      page.getByRole('button', { name: 'Switch vault', exact: true })
    ).toBeVisible({ timeout: 20_000 });
    await page.waitForFunction(
      (key) => localStorage.getItem(key) !== null,
      'notes-app:vault-summary:v1:vault:default'
    );

    // A new vault is selected, not opened.
    let vaults = await sheet(page);
    await vaults.dialog.getByText('Create vault', { exact: true }).click();
    await vaults.dialog.getByPlaceholder('Vault name').fill('Pocket');
    await vaults.dialog
      .getByRole('button', { name: 'Create', exact: true })
      .click();
    const pocket = vaults.panel('Pocket');
    await expect(pocket).toContainText('Open this vault once');
    await pocket.getByRole('button', { name: 'Open', exact: true }).click();
    await expect(page).toHaveTitle('Pocket – Mindstream Notes', {
      timeout: 20_000
    });

    // The current vault offers no way to open it or delete it.
    vaults = await sheet(page);
    await expect(vaults.panel('Pocket').getByRole('button')).toHaveText([
      'Rename'
    ]);

    // Another vault shows what it last wrote about itself.
    await vaults.row('Default').click();
    const first = vaults.panel('Default');
    await expect(first).toContainText('Local only, not synced');
    await expect(first).toContainText(/\d+ notes?/);

    // Renaming can be cancelled without a keyboard.
    await first.getByRole('button', { name: 'Rename' }).click();
    await first.getByRole('textbox').fill('Home');
    await first.getByRole('button', { name: 'Cancel' }).click();
    await expect(vaults.row('Default')).toBeVisible();
    await first.getByRole('button', { name: 'Rename' }).click();
    await first.getByRole('textbox').fill('Home');
    await vaults.panel('Default').getByRole('button', { name: 'Save' }).click();
    await expect(vaults.row('Home')).toBeVisible();

    await vaults.panel('Home').getByRole('button', { name: 'Delete' }).click();
    await page
      .getByRole('alertdialog')
      .getByRole('button', { name: 'Delete', exact: true })
      .click();
    await expect(vaults.row('Home')).toHaveCount(0);
    await expect(vaults.panel('Pocket')).toBeVisible();

    // A vault another tab owns can only be renamed from here.
    await vaults.dialog.getByText('Create vault', { exact: true }).click();
    await vaults.dialog.getByPlaceholder('Vault name').fill('Spare');
    await vaults.dialog
      .getByRole('button', { name: 'Create', exact: true })
      .click();
    await expect(vaults.panel('Spare')).toBeVisible();
    const spare = await page.evaluate(
      () =>
        (
          JSON.parse(localStorage.getItem('mindstream:browser-vaults:v1')!) as {
            vaults: { id: string; name: string }[];
          }
        ).vaults.find((vault) => vault.name === 'Spare')!.id
    );
    const other = await page.context().newPage();
    await other.goto(`/?vault=${spare}`);
    await expect(other).toHaveTitle('Spare – Mindstream Notes', {
      timeout: 20_000
    });
    await vaults.dialog.getByRole('button', { name: 'Close' }).click();
    vaults = await sheet(page);
    // Its row reads "Spare Open": the badge says where it is.
    await vaults.dialog.getByRole('button', { name: /^Spare/ }).click();
    await expect(vaults.panel('Spare')).toContainText('Open in another tab');
    await expect(vaults.panel('Spare').getByRole('button')).toHaveText([
      'Rename'
    ]);

    // Once that tab closes and lets the vault go, the open sheet offers it.
    await other.close();
    await expect(
      vaults.panel('Spare').getByRole('button', { name: 'Open', exact: true })
    ).toBeVisible({ timeout: 15_000 });
  });
});
