import { test, expect } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { builds } from './build';
import {
  bootControlled,
  controllerVersion,
  expectManifest,
  hide,
  welcome
} from './helpers';
import { serveBuild } from './static-server';

function buildId(dir: string): string {
  return JSON.parse(readFileSync(`${dir}/_app/version.json`, 'utf8')).version;
}

function entry(dir: string): string {
  return readFileSync(`${dir}/index.html`, 'utf8').match(
    /\/_app\/immutable\/entry\/app\.[^"]+\.js/
  )![0];
}

async function server() {
  return serveBuild(builds.a);
}

test('the app installs and opens offline with the notes it saved', async ({
  page,
  context
}) => {
  const site = await server();
  try {
    await bootControlled(page, site.url);
    await expectManifest(page);
    await welcome(page).click();
    const editor = page.locator('.ProseMirror').first();
    await editor.fill('Saved before going offline');
    await page.close();
  } finally {
    await site.stop();
  }

  const offline = await context.newPage();
  await offline.goto(site.url);
  await welcome(offline).click();
  await expect(offline.locator('.ProseMirror').first()).toHaveText(
    'Saved before going offline'
  );
  // Settings is a chunk of its own, loaded on first use.
  await offline.getByRole('button', { name: 'Open settings' }).click();
  const settings = offline.getByRole('dialog');
  await settings.getByRole('button', { name: /^Data/ }).first().click();
  await expect(settings.getByTestId('browser-storage')).toBeVisible();
});

test('a new version waits for a safe moment, then takes over without losing an edit', async ({
  page
}) => {
  const site = await server();
  try {
    await bootControlled(page, site.url);
    expect(await controllerVersion(page)).toBe(buildId(builds.a));
    const workers: string[] = JSON.parse(
      readFileSync(
        `${builds.a}/_app/immutable/workers/files.${buildId(builds.a)}.json`,
        'utf8'
      )
    );
    const oldWorker = `/${workers.find((file) => file.includes('sqlite.worker'))}`;
    await welcome(page).click();
    const editor = page.locator('.ProseMirror').first();
    await editor.fill('Typed on the old version');
    await page.evaluate(() => {
      (window as unknown as { oldPage: boolean }).oldPage = true;
    });

    site.deploy(builds.b);
    const waiting = page.waitForEvent('console', (message) =>
      message.text().includes(`${buildId(builds.b)} waits for a moment`)
    );
    await page.evaluate(async () => {
      const changed = new Promise((resolve) =>
        navigator.serviceWorker.addEventListener('controllerchange', resolve, {
          once: true
        })
      );
      await (await navigator.serviceWorker.getRegistration())!.update();
      await changed;
    });
    expect(await controllerVersion(page)).toBe(buildId(builds.b));
    await waiting;
    expect(
      (await page.evaluate(() => caches.keys()))
        .filter((key) => key.startsWith('mindstream-app:'))
        .sort()
    ).toEqual(
      [buildId(builds.a), buildId(builds.b)].map((id) => `mindstream-app:${id}`)
    );

    // The tab is in use, so it stays on the old version. The server no longer
    // has the old storage worker, and the new service worker still answers.
    expect((await fetch(new URL(oldWorker, site.url))).status).toBe(404);
    expect(
      await page.evaluate(async (url) => (await fetch(url)).status, oldWorker)
    ).toBe(200);
    expect(
      await page.evaluate(() => (window as { oldPage?: boolean }).oldPage)
    ).toBe(true);

    // Switching away right after typing: the reload waits for the save.
    await editor.fill('Typed just before switching away');
    const reloaded = page.waitForEvent('load');
    await hide(page);
    await reloaded;
    await expect(page.locator(`link[href="${entry(builds.b)}"]`)).toHaveCount(
      1
    );
    await welcome(page).click();
    await expect(page.locator('.ProseMirror').first()).toHaveText(
      'Typed just before switching away'
    );
  } finally {
    await site.stop();
  }
});
