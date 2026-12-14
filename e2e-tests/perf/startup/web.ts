import { chromium, type Page } from '@playwright/test';
import { mkdtempSync, rmSync } from 'node:fs';
import { basename, join } from 'node:path';
import {
  TREE_SHOWN,
  type Options,
  type Sample,
  type VaultKind
} from './common.js';
import { precompressed, serve, spkiHash } from './server.js';

// The profile's HTTP cache, V8's code cache, and the service worker with the
// app it cached. The vault (OPFS) and local storage stay.
const APP_CACHES = ['Cache', 'Code Cache', 'Service Worker'];
const STEP_MS = 30 * 60_000;

export async function benchWeb(
  options: Options,
  vaults: { kind: VaultKind; folder?: string }[],
  build: string
): Promise<Record<string, Sample[]>> {
  const site = await serve(
    await precompressed(build, join(options.cache, 'web')),
    options.link,
    options.h2 ? { certDir: join(options.cache, 'cert') } : undefined
  );
  const args = [
    '--disable-renderer-backgrounding',
    '--disable-background-timer-throttling',
    // Chromium keeps nothing in the HTTP cache from a site with a certificate
    // error; trusting this one key keeps the cache as it is in real use.
    ...(options.h2
      ? [
          `--ignore-certificate-errors-spki-list=${spkiHash(join(options.cache, 'cert'))}`
        ]
      : [])
  ];
  const results: Record<string, Sample[]> = {};
  try {
    for (const { kind, folder } of vaults) {
      const samples: Sample[] = [];
      results[kind] = samples;
      if (kind === 'empty')
        for (let run = 0; run < options.runs; run++) {
          const profile = mkdtempSync(join(options.cache, 'web-profile-'));
          try {
            samples.push(
              await load(profile, args, site, 'first visit', options.headed)
            );
            log(kind, samples.at(-1)!);
          } finally {
            rmSync(profile, { recursive: true, force: true });
          }
        }
      const profile = mkdtempSync(join(options.cache, 'web-profile-'));
      try {
        await prepare(profile, args, site.url, folder, options.headed);
        for (let run = 0; run < options.runs; run++) {
          for (const cache of APP_CACHES)
            rmSync(join(profile, 'Default', cache), {
              recursive: true,
              force: true
            });
          samples.push(await load(profile, args, site, 'cold', options.headed));
          log(kind, samples.at(-1)!);
          samples.push(await load(profile, args, site, 'warm', options.headed));
          log(kind, samples.at(-1)!);
        }
      } finally {
        rmSync(profile, { recursive: true, force: true });
      }
    }
  } finally {
    await site.stop();
  }
  return results;
}

function log(kind: string, sample: Sample) {
  console.error(
    `[web ${kind}] ${sample.start}: ${sample.ms} ms` +
      (sample.sentKiB !== undefined ? `, ${sample.sentKiB} KiB sent` : '')
  );
}

async function open(profile: string, args: string[], headed: boolean) {
  // A restored session would open a second tab of the app, which waits for
  // the first to let go of the vault.
  rmSync(join(profile, 'Default', 'Sessions'), {
    recursive: true,
    force: true
  });
  const context = await chromium.launchPersistentContext(profile, {
    headless: !headed,
    args,
    viewport: { width: 1600, height: 1000 }
  });
  const page = context.pages()[0] ?? (await context.newPage());
  page.on('pageerror', (error) => console.error('page error:', error.message));
  return { context, page };
}

/** Navigation start to the file tree's first frame, from the app's mark. */
async function treeShown(page: Page): Promise<number> {
  const handle = await page.waitForFunction(
    (name) => performance.getEntriesByName(name)[0]?.startTime,
    TREE_SHOWN,
    { timeout: STEP_MS, polling: 100 }
  );
  return Math.round((await handle.jsonValue()) as number);
}

/** Waits until the service worker has installed the app, so the next start
 * can be served by it. */
async function installed(page: Page): Promise<void> {
  await page.evaluate(() => navigator.serviceWorker.ready);
}

async function load(
  profile: string,
  args: string[],
  site: { url: string; sent(): number },
  start: Sample['start'],
  headed: boolean
): Promise<Sample> {
  const { context, page } = await open(profile, args, headed);
  try {
    const before = site.sent();
    await page.goto(site.url);
    const ms = await treeShown(page);
    const sentKiB = Math.round((site.sent() - before) / 1024);
    await installed(page);
    return { start, ms, sentKiB };
  } finally {
    await context.close();
  }
}

/** A profile with the vault in place and the app installed. */
async function prepare(
  profile: string,
  args: string[],
  url: string,
  folder: string | undefined,
  headed: boolean
): Promise<void> {
  const { context, page } = await open(profile, args, headed);
  try {
    await page.goto(url);
    await treeShown(page);
    await installed(page);
    if (!folder) return;
    console.error(`[web] importing ${folder}`);
    await page.getByRole('button', { name: 'Open settings' }).click();
    const settings = page.getByRole('dialog');
    await settings.getByRole('button', { name: /^Data/ }).first().click();
    await settings
      .getByRole('button', { name: 'Import notes', exact: true })
      .click();
    const dialog = page.getByRole('alertdialog');
    const [chooser] = await Promise.all([
      page.waitForEvent('filechooser'),
      dialog.getByRole('button', { name: /Choose a folder/ }).click()
    ]);
    await chooser.setFiles(folder);
    await dialog.getByRole('button', { name: 'Import', exact: true }).click();
    await dialog.getByText('Import finished').waitFor({ timeout: STEP_MS });
    await page.keyboard.press('Escape');
    await page.keyboard.press('Escape');
    await page
      .getByRole('group', { name: 'File tree' })
      .getByText(basename(folder), { exact: true })
      .waitFor({ timeout: STEP_MS });
  } finally {
    await context.close();
  }
}
