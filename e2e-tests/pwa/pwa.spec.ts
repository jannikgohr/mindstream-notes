import { test, expect, type Page } from '@playwright/test';
import { clickFileTreeCreateAction } from '../browser/file-tree-toolbar';
import { cpSync, readFileSync, rmSync } from 'node:fs';
import { builds, subpath } from './build';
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
  // So is the worker that makes a backup.
  await settings.getByRole('button', { name: 'Back up now' }).click();
  await expect(offline.getByRole('alertdialog')).toContainText('Backup saved', {
    timeout: 30_000
  });
});

test('a copy on a host without headers runs no script but its own', async ({
  page
}) => {
  const site = await server();
  try {
    // The app draws all of these itself, so seeing one means its scripts ran.
    const pages = {
      '': page.getByRole('button').first(),
      'vault-picker': page.getByRole('button').first(),
      'no-such-page': page.getByRole('heading', { name: '404' })
    };
    for (const [path, drawn] of Object.entries(pages)) {
      await page.goto(site.url + path);
      await expect(drawn).toBeVisible();
      const ran = await page.evaluate(() => {
        const script = document.createElement('script');
        script.textContent = 'window.__injected = true';
        document.head.append(script);
        return '__injected' in window;
      });
      expect(ran, `/${path}`).toBe(false);
    }
  } finally {
    await site.stop();
  }
});

test('the first install waits for the storage engine and only revalidates it', async ({
  page
}) => {
  const site = await server();
  try {
    await bootControlled(page, site.url);
    const urls = site.requests.map((request) => request.url);
    expect(
      urls.findIndex((url) => url.startsWith('/browser-wasm/storage_bg.wasm'))
    ).toBeLessThan(urls.indexOf('/service-worker.js'));
    // Chromium's in-memory cache, which a fresh context gets, keeps no file
    // the size of the Wasm, so its loader shows the revalidation.
    expect(
      site.requests
        .filter((request) => request.url.startsWith('/browser-wasm/storage.js'))
        .map((request) => request.conditional)
    ).toEqual([false, true]);
  } finally {
    await site.stop();
  }
});

test('under a subpath the app installs in its own scope and opens offline', async ({
  page,
  context
}) => {
  const site = await serveBuild(builds.sub, subpath);
  try {
    await bootControlled(page, site.url);
    expect(
      await page.evaluate(
        async () => (await navigator.serviceWorker.getRegistration())?.scope
      )
    ).toBe(site.url);
    await expectManifest(page);
    await welcome(page).click();
    await page.locator('.ProseMirror').first().fill('Saved under a subpath');
    await page.close();
  } finally {
    await site.stop();
  }

  const offline = await context.newPage();
  await offline.goto(site.url);
  await welcome(offline).click();
  await expect(offline.locator('.ProseMirror').first()).toHaveText(
    'Saved under a subpath'
  );
});

/** Keeps note saves from reaching the storage worker until released. */
function holdSaves() {
  const held: [Worker, unknown][] = [];
  const send = Worker.prototype.postMessage;
  const page = window as unknown as {
    holding?: boolean;
    releaseSaves(): void;
  };
  Worker.prototype.postMessage = function (
    this: Worker,
    message: { method?: string; args?: { command?: string } }
  ) {
    if (
      page.holding &&
      message?.method === 'invoke' &&
      message.args?.command === 'save_note'
    )
      held.push([this, message]);
    // eslint-disable-next-line prefer-rest-params
    else send.apply(this, arguments as never);
  } as typeof Worker.prototype.postMessage;
  page.releaseSaves = () => {
    page.holding = false;
    for (const [worker, message] of held.splice(0)) send.call(worker, message);
  };
}

async function createVault(page: Page, name: string): Promise<void> {
  await page
    .getByRole('button', { name: 'Switch vault', exact: true })
    .first()
    .click();
  await page.getByText('Create vault', { exact: true }).click();
  await page.getByPlaceholder('Vault name').fill(name);
  await page.getByRole('button', { name: 'Create', exact: true }).click();
  await expect(
    page.getByRole('button', { name: 'Switch vault', exact: true }).first()
  ).toContainText(name, { timeout: 30_000 });
}

test('a new version waits until the tab is hidden and its edits are saved', async ({
  page
}) => {
  // Time runs as usual; the test only skips the waits it has to prove.
  await page.clock.install();
  await page.addInitScript(holdSaves);
  const site = await server();
  try {
    await bootControlled(page, site.url);
    expect(await controllerVersion(page)).toBe(buildId(builds.a));
    const { workers }: { workers: string[] } = JSON.parse(
      readFileSync(
        `${builds.a}/_app/immutable/precache.${buildId(builds.a)}.json`,
        'utf8'
      )
    );
    const oldWorker = `/${workers.find((file) => file.includes('sqlite.worker'))}`;
    // A vault other than the first keeps its journal under its own keys.
    await createVault(page, 'Work');
    await clickFileTreeCreateAction(page, 'New note');
    const title = page
      .getByRole('textbox', { name: 'New note', exact: true })
      .or(page.getByRole('textbox', { name: 'Note title', exact: true }))
      .first();
    await title.fill('Update draft');
    await title.press('Enter');
    const item = page
      .getByRole('group', { name: 'File tree' })
      .getByRole('button', { name: 'Update draft', exact: true });
    await item.click();
    const editor = page.locator('.ProseMirror').first();
    await editor.fill('Typed on the old version');
    await page.evaluate(() => {
      (window as unknown as { oldPage: boolean }).oldPage = true;
    });
    const oldPage = () =>
      page.evaluate(() => (window as { oldPage?: boolean }).oldPage);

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
    expect(await oldPage()).toBe(true);

    // Switching away with a save still on its way: the tab waits for it.
    await page.evaluate(() => {
      (window as unknown as { holding: boolean }).holding = true;
    });
    await editor.fill('Typed just before switching away');
    await hide(page);
    await page.clock.fastForward(20_000);
    // The updater marks the session synchronously before it reloads.
    expect(
      await page.evaluate(() =>
        sessionStorage.getItem('mindstream:app-update:reloaded-for')
      )
    ).toBeNull();
    expect(await oldPage()).toBe(true);

    const reloaded = page.waitForEvent('load');
    await page.evaluate(() =>
      (window as unknown as { releaseSaves(): void }).releaseSaves()
    );
    await page.clock.fastForward(20_000);
    await reloaded;
    await expect(page.locator(`link[href="${entry(builds.b)}"]`)).toHaveCount(
      1
    );
    await item.click();
    await expect(page.locator('.ProseMirror').first()).toHaveText(
      'Typed just before switching away'
    );
  } finally {
    await site.stop();
  }
});

test('an install that overlaps a deploy fails instead of caching two builds', async ({
  page
}) => {
  // A deploy that copies hashed files first and pages last, caught midway.
  const midway = `${builds.b}-midway-${test.info().parallelIndex}`;
  rmSync(midway, { recursive: true, force: true });
  cpSync(builds.b, midway, { recursive: true });
  for (const html of ['index.html', 'vault-picker/index.html'])
    cpSync(`${builds.a}/${html}`, `${midway}/${html}`);
  const site = await server();
  try {
    await bootControlled(page, site.url);
    const update = () =>
      page.evaluate(async () => {
        const registration = (await navigator.serviceWorker.getRegistration())!;
        const found = new Promise<ServiceWorker>((resolve) =>
          registration.addEventListener(
            'updatefound',
            () => resolve(registration.installing!),
            { once: true }
          )
        );
        await registration.update().catch(() => {});
        const worker = await found;
        return new Promise<string>((resolve) => {
          const settled = () => {
            if (['activated', 'redundant'].includes(worker.state))
              resolve(worker.state);
          };
          worker.addEventListener('statechange', settled);
          settled();
        });
      });
    site.deploy(midway);
    expect(await update()).toBe('redundant');
    expect(await controllerVersion(page)).toBe(buildId(builds.a));
    site.deploy(builds.b);
    expect(await update()).toBe('activated');
    expect(await controllerVersion(page)).toBe(buildId(builds.b));
  } finally {
    await site.stop();
    rmSync(midway, { recursive: true, force: true });
  }
});
