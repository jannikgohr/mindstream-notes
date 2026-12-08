import { test, expect } from '@playwright/test';
import { fileURLToPath } from 'node:url';
import { bootControlled, expectManifest, welcome } from '../pwa/helpers';
import { serveBuild } from '../pwa/static-server';

// The build `pnpm build:demo` made, served under the same subpath, by a server
// the test can stop.
const build = fileURLToPath(new URL('../../.output/build', import.meta.url));
const base = (process.env.BROWSER_BASE_PATH ?? '/mindstream-notes').replace(
  /\/+$/,
  ''
);

test.use({ serviceWorkers: 'allow' });

test('the demo installs under its subpath and opens offline', async ({
  page,
  context,
  browserName
}) => {
  test.skip(
    browserName === 'webkit',
    'Linux WebKit has no OPFS, so the app cannot open a vault'
  );
  const site = await serveBuild(build, base);
  try {
    await bootControlled(page, site.url);
    expect(
      await page.evaluate(
        async () => (await navigator.serviceWorker.getRegistration())?.scope
      )
    ).toBe(site.url);
    await expectManifest(page);
    await welcome(page).click();
    await page.locator('.ProseMirror').first().fill('Demo edit made online');
    await page.close();
  } finally {
    await site.stop();
  }

  const offline = await context.newPage();
  await offline.goto(site.url);
  await expect(
    offline.getByRole('complementary', { name: 'Web demo' })
  ).toBeVisible();
  await welcome(offline).click();
  await expect(offline.locator('.ProseMirror').first()).toHaveText(
    'Demo edit made online'
  );
});
