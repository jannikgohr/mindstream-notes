import { test, expect } from '../sqlite/fixtures';
import { existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import type { BrowserContext, Page } from '@playwright/test';

// Run the production build under the same subpath as GitHub Pages. No Vite
// development server or fixture API can hide missing assets or failed saves.
test('demo notes persist through reload and reset restores the samples', async ({
  page
}) => {
  const failedAssets: string[] = [];
  page.on('response', (response) => {
    if (
      response.url().startsWith('http://localhost:1453/') &&
      response.status() >= 400
    )
      failedAssets.push(`${response.status()} ${response.url()}`);
  });
  await page.goto('./');
  if (test.info().project.name === 'webkit')
    test.skip(
      !(await page.evaluate(
        () => typeof navigator.storage?.getDirectory === 'function'
      )),
      'This WebKit has no OPFS API'
    );
  const banner = page.getByRole('complementary', { name: 'Web demo' });
  await expect(banner).toContainText('Notes stay in this browser');
  await expect(
    banner.getByRole('link', { name: 'Download the app' })
  ).toHaveAttribute(
    'href',
    'https://github.com/jannikgohr/mindstream-notes#install'
  );
  await expect(
    page.getByRole('complementary', { name: 'Browser testing' })
  ).toHaveCount(0);
  const welcome = page
    .getByRole('group', { name: 'File tree' })
    .getByRole('button', {
      name: 'Welcome',
      exact: true
    });
  await expect(welcome).toBeVisible({ timeout: 30_000 });
  // The demo is not an app to install or keep offline.
  await expect(page.locator('link[rel="manifest"]')).toHaveCount(0);
  expect((await page.request.get('service-worker.js')).status()).toBe(404);
  expect(
    await page.evaluate(
      async () => (await navigator.serviceWorker.getRegistrations()).length
    )
  ).toBe(0);
  await welcome.click();
  const editor = page.locator('.ProseMirror').first();
  await expect(editor).toContainText('This is a demo of Mindstream Notes');
  await editor.fill('My saved demo edit');
  // A reload immediately after typing also exercises pending-edit recovery.
  await page.reload();
  await expect(welcome).toBeVisible({ timeout: 30_000 });
  await welcome.click();
  await expect(editor).toContainText('My saved demo edit');

  // Cancelling must leave edits intact.
  page.once('dialog', (dialog) => dialog.dismiss());
  await banner.getByRole('button', { name: 'Reset demo', exact: true }).click();
  await expect(editor).toContainText('My saved demo edit');
  page.once('dialog', (dialog) => dialog.accept());
  await Promise.all([
    page.waitForEvent('load'),
    banner.getByRole('button', { name: 'Reset demo', exact: true }).click()
  ]);
  await expect(welcome).toBeVisible({ timeout: 30_000 });
  await welcome.click();
  await expect(editor).toContainText('This is a demo of Mindstream Notes');
  await expect(editor).not.toContainText('My saved demo edit');
  await page.reload();
  await expect(welcome).toBeVisible({ timeout: 30_000 });
  await welcome.click();
  await expect(editor).toContainText('This is a demo of Mindstream Notes');
  expect(failedAssets).toEqual([]);
});

test.describe('mobile demo settings', () => {
  test.use({
    userAgent:
      'Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 ' +
      '(KHTML, like Gecko) Chrome/126.0.0.0 Mobile Safari/537.36',
    viewport: { width: 412, height: 915 },
    hasTouch: true
  });

  test('settings keep the demo banner and hide unsupported account controls', async ({
    page
  }) => {
    await page.goto('./');
    if (test.info().project.name === 'webkit')
      test.skip(
        !(await page.evaluate(
          () => typeof navigator.storage?.getDirectory === 'function'
        )),
        'This WebKit has no OPFS API'
      );
    const pageBanner = page.getByRole('complementary', { name: 'Web demo' });
    await expect(pageBanner).toContainText('Notes stay in this browser');
    // One line on a phone, the actions behind a toggle.
    expect((await pageBanner.boundingBox())!.height).toBeLessThan(48);
    await expect(
      pageBanner.getByRole('button', { name: 'Reset demo' })
    ).toHaveCount(0);
    await expect(
      page.getByRole('img', { name: 'Demo', exact: true })
    ).toBeVisible();
    await expect(
      page.getByRole('button', { name: 'Switch vault' })
    ).toHaveCount(0);
    const tabs = page.getByRole('navigation', { name: 'Primary' });
    await expect(tabs.getByRole('button', { name: 'Home' })).toBeVisible();
    await expect(tabs.getByRole('button', { name: 'Shared' })).toHaveCount(0);
    await page.getByRole('button', { name: 'Settings', exact: true }).click();
    const overview = page.getByRole('dialog', {
      name: 'Settings',
      exact: true
    });
    await expect(
      overview.getByRole('complementary', { name: 'Web demo' })
    ).toBeVisible();
    await page
      .getByRole('button', { name: 'Account & Sync', exact: true })
      .click();
    const settings = page.getByRole('dialog', {
      name: 'Account & Sync',
      exact: true
    });
    await expect(settings).toContainText("This demo can't sign in or sync");
    await expect(
      settings.getByRole('link', { name: 'Host your own server' })
    ).toHaveAttribute(
      'href',
      'https://github.com/jannikgohr/mindstream-notes/blob/main/docs/self-hosting.md'
    );
    const banner = settings.getByRole('complementary', { name: 'Web demo' });
    await banner.getByRole('button', { name: 'Demo actions' }).click();
    await banner
      .getByRole('button', { name: 'Reset demo', exact: true })
      .click({ trial: true });
    await expect(
      banner.getByRole('link', { name: 'Download the app' })
    ).toHaveAttribute(
      'href',
      'https://github.com/jannikgohr/mindstream-notes#install'
    );
    await expect(settings.getByRole('textbox')).toHaveCount(0);
    await expect(settings.getByRole('radio')).toHaveCount(0);
    await expect(
      settings.getByRole('button', { name: /sign in|create account/i })
    ).toHaveCount(0);
    await settings.getByRole('button', { name: 'Back', exact: true }).click();
    await page.getByRole('button', { name: 'Appearance', exact: true }).click();
    await expect(
      page.getByRole('dialog', { name: 'Appearance', exact: true })
    ).toBeVisible();
  });
});

test('the demo leaves the developer pages out', () => {
  for (const page of ['vault-picker', 'sqlite-proof'])
    expect(
      existsSync(
        fileURLToPath(new URL(`../../.output/build/${page}`, import.meta.url))
      )
    ).toBe(false);
});

test('the demo offers no sign-in and points to the app and self-hosting', async ({
  page
}) => {
  // A browser that keeps the data anyway would show no button either.
  await page.addInitScript(() => {
    navigator.storage.persisted = async () => false;
  });
  await page.goto('./');
  if (test.info().project.name === 'webkit')
    test.skip(
      !(await page.evaluate(
        () => typeof navigator.storage?.getDirectory === 'function'
      )),
      'This WebKit has no OPFS API'
    );
  const nav = page.getByRole('navigation', { name: 'Primary' });
  await expect(nav.getByRole('button', { name: 'Home' })).toBeVisible({
    timeout: 30_000
  });
  await expect(nav.getByRole('button', { name: 'Shared' })).toHaveCount(0);
  await expect(page.getByText('Sign in to share')).toHaveCount(0);
  await nav.getByRole('button', { name: 'Trash' }).click();
  await expect(page.getByRole('group', { name: 'Trash' })).toHaveCount(0);

  await page.getByRole('button', { name: 'Open settings' }).click();
  const settings = page.getByRole('dialog');
  await settings
    .getByRole('button', { name: /^Account/ })
    .first()
    .click();
  await expect(settings).toContainText("This demo can't sign in or sync");
  await expect(
    settings.getByRole('link', { name: 'Download the app' })
  ).toHaveAttribute(
    'href',
    'https://github.com/jannikgohr/mindstream-notes#install'
  );
  await expect(
    settings.getByRole('button', { name: /sign in|create account/i })
  ).toHaveCount(0);

  await settings.getByRole('button', { name: /^Data/ }).first().click();
  const storage = settings.getByTestId('browser-storage');
  await expect(storage).toContainText('may delete your notes');
  await expect(storage).toContainText('use Back up now');
  await expect(
    settings.getByRole('button', { name: 'Ask to keep them' })
  ).toHaveCount(0);

  await settings
    .getByRole('button', { name: /^General/ })
    .first()
    .click();
  await expect(settings).toContainText(
    'Choose appearance and editing preferences.'
  );
  await settings.getByRole('button', { name: 'Run setup again' }).click();
  const steps = page.getByRole('navigation', { name: 'Setup progress' });
  await expect(steps.getByRole('listitem')).toHaveText([
    /Appearance/,
    /Editing/,
    /Get started/
  ]);
  await expect(page.getByRole('heading', { level: 1 })).toHaveText(
    'Find a look that feels right'
  );
});

test('the samples follow the app language when the demo starts over', async ({
  page
}) => {
  await page.goto('./');
  if (test.info().project.name === 'webkit')
    test.skip(
      !(await page.evaluate(
        () => typeof navigator.storage?.getDirectory === 'function'
      )),
      'This WebKit has no OPFS API'
    );
  const tree = page.getByRole('group', { name: 'File tree' });
  await expect(
    tree.getByRole('button', { name: 'Welcome', exact: true })
  ).toBeVisible({ timeout: 30_000 });
  await page.evaluate(() => localStorage.setItem('notes-app:language', 'de'));
  page.once('dialog', (dialog) => dialog.accept());
  await Promise.all([
    page.waitForEvent('load'),
    page
      .getByRole('complementary', { name: 'Web demo' })
      .getByRole('button', { name: 'Reset demo', exact: true })
      .click()
  ]);
  const baum = page.getByRole('group', { name: 'Dateibaum' });
  const welcome = baum.getByRole('button', { name: 'Willkommen', exact: true });
  await expect(welcome).toBeVisible({ timeout: 30_000 });
  await expect(
    baum.getByRole('button', { name: 'Plane deine Woche', exact: true })
  ).toBeVisible();
  await welcome.click();
  await expect(page.locator('.ProseMirror').first()).toContainText(
    'Das ist eine Demo von Mindstream Notes'
  );
});

const VAULT_SETTINGS = 'notes-app:settings:v1:vault:default';

/** Listens for the next value another page of the demo's origin writes to
 *  `key`. Settings are saved a moment after the change. */
async function nextWrite(context: BrowserContext, key: string) {
  const watcher = await context.newPage();
  await watcher.goto('app-logo.png');
  await watcher.evaluate((key) => {
    (window as unknown as { written: Promise<string | null> }).written =
      new Promise((resolve) =>
        addEventListener('storage', (event) => {
          if (event.key === key) resolve(event.newValue);
        })
      );
  }, key);
  // Wrapped, so awaiting this function waits for the listener only.
  return {
    value: watcher
      .evaluate(
        () => (window as unknown as { written: Promise<string | null> }).written
      )
      .finally(() => watcher.close())
  };
}

async function openDemo(page: Page) {
  await page.goto('./');
  if (test.info().project.name === 'webkit')
    test.skip(
      !(await page.evaluate(
        () => typeof navigator.storage?.getDirectory === 'function'
      )),
      'This WebKit has no OPFS API'
    );
  await expect(
    page
      .getByRole('group', { name: 'File tree' })
      .getByRole('button', { name: 'Welcome', exact: true })
  ).toBeVisible({ timeout: 30_000 });
}

/** Turns "Folders first" off, a setting of the demo's vault. */
async function changeVaultSetting(page: Page) {
  const saved = await nextWrite(page.context(), VAULT_SETTINGS);
  await page.getByRole('button', { name: 'Open settings' }).click();
  const settings = page.getByRole('dialog');
  await settings
    .getByRole('button', { name: /^Appearance/ })
    .first()
    .click();
  const foldersFirst = settings.getByRole('switch', { name: 'Folders first' });
  await expect(foldersFirst).toHaveAttribute('aria-checked', 'true');
  await foldersFirst.click();
  expect(await saved.value).toContain('"appearance.foldersFirst":false');
  return foldersFirst;
}

async function resetDemo(page: Page) {
  page.once('dialog', (dialog) => dialog.accept());
  await Promise.all([
    page.waitForEvent('load'),
    page
      .getByRole('complementary', { name: 'Web demo' })
      .getByRole('button', { name: 'Reset demo', exact: true })
      .click()
  ]);
}

test('reset demo also forgets settings, plugin switches and plugin storage', async ({
  page
}) => {
  await openDemo(page);
  const foldersFirst = await changeVaultSetting(page);
  const settings = page.getByRole('dialog');
  const typst = settings
    .getByRole('group', { name: 'Typst' })
    .getByRole('switch');
  await settings
    .getByRole('button', { name: /^Plugins/ })
    .first()
    .click();
  await expect(typst).toHaveAttribute('aria-checked', 'false');
  await typst.click();
  await expect(typst).toHaveAttribute('aria-checked', 'true');
  await page.keyboard.press('Escape');
  // What a plugin keeps lives in the vault's directory.
  const pluginFile = (write: boolean) =>
    page.evaluate(async (write) => {
      const root = await navigator.storage.getDirectory();
      try {
        const vault = await root.getDirectoryHandle(
          '.mindstream-browser-test-pages-demo'
        );
        const data = await vault.getDirectoryHandle('plugin-data', {
          create: write
        });
        const plugin = await data.getDirectoryHandle('probe', {
          create: write
        });
        await plugin.getFileHandle('kept.json', { create: write });
        return true;
      } catch {
        return false;
      }
    }, write);
  expect(await pluginFile(true)).toBe(true);

  await resetDemo(page);
  await expect(
    page
      .getByRole('group', { name: 'File tree' })
      .getByRole('button', { name: 'Welcome', exact: true })
  ).toBeVisible({ timeout: 30_000 });
  expect(await pluginFile(false)).toBe(false);
  await page.getByRole('button', { name: 'Open settings' }).click();
  await settings
    .getByRole('button', { name: /^Appearance/ })
    .first()
    .click();
  await expect(foldersFirst).toHaveAttribute('aria-checked', 'true');
  await settings
    .getByRole('button', { name: /^Plugins/ })
    .first()
    .click();
  await expect(typst).toHaveAttribute('aria-checked', 'false');
});

test('a second tab cannot reset the demo under the tab that has it open', async ({
  page,
  context
}) => {
  await openDemo(page);
  // Written directly: in Chromium a tab opened after another opened Settings
  // can fail to load its chunks, which is not what this test is about.
  const before = '{"appearance.foldersFirst":false}';
  await page.evaluate(
    ([key, value]) => localStorage.setItem(key, value),
    [VAULT_SETTINGS, before]
  );

  const second = await context.newPage();
  await second.goto('./');
  await expect(second.getByText('open in another tab')).toBeVisible({
    timeout: 30_000
  });
  await resetDemo(second);
  await expect(second.getByText('Could not reset the demo')).toBeVisible();
  expect(
    await page.evaluate((key) => localStorage.getItem(key), VAULT_SETTINGS)
  ).toBe(before);
});

test('a browser that cannot store notes gets one message and the download link', async ({
  page
}) => {
  await page.goto('./');
  test.skip(
    await page.evaluate(
      () => typeof navigator.storage?.getDirectory === 'function'
    ),
    'Only a browser without OPFS, such as Linux WebKit, shows this'
  );
  await expect(
    page.getByRole('heading', { name: "This browser can't store notes" })
  ).toBeVisible({ timeout: 30_000 });
  await expect(
    page.getByRole('link', { name: 'Download the app' })
  ).toHaveAttribute(
    'href',
    'https://github.com/jannikgohr/mindstream-notes#install'
  );
  await expect(page.getByRole('group', { name: 'File tree' })).toHaveCount(0);
});
