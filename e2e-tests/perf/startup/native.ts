import { spawn, spawnSync } from 'node:child_process';
import {
  closeSync,
  mkdtempSync,
  openSync,
  readdirSync,
  readFileSync,
  readlinkSync,
  rmSync
} from 'node:fs';
import { basename, join } from 'node:path';
import { remote } from 'webdriverio';
import {
  stopTauriDriverTree,
  tauriDriverPath
} from '../../app/helpers/preflight.js';
import { startTestKeyring } from '../../app/helpers/test-keyring.js';
import { webviewEnvironment } from '../../app/helpers/worker-isolation.js';
import { type Options, type Sample, type VaultKind } from './common.js';

const PORT = 4460;
const STEP_MS = 30 * 60_000;

type Browser = WebdriverIO.Browser;

export async function benchNative(
  options: Options,
  vaults: { kind: VaultKind; folder?: string }[],
  exe: string
): Promise<Record<string, Sample[]>> {
  // A private session bus and keyring, as the app suites use: the app reads
  // its saved sign-ins at start, and a keyring that has to be unlocked or
  // is missing would stall it.
  await startTestKeyring();
  const results: Record<string, Sample[]> = {};
  for (const { kind, folder } of vaults) {
    const samples: Sample[] = [];
    results[kind] = samples;
    const profile = mkdtempSync(join(options.cache, `native-${kind}-`));
    const env = {
      ...process.env,
      ...webviewEnvironment(profile),
      MINDSTREAM_PROFILE_DIR: profile,
      MINDSTREAM_ROOT_DIR: join(profile, '.app-root'),
      MINDSTREAM_PROFILE_ID: 'bench-startup',
      MINDSTREAM_DICTIONARY_DIR: join(profile, 'dictionaries'),
      ...(folder ? { MINDSTREAM_E2E_IMPORT_FOLDER: folder } : {})
    };
    // The driver's output carries the app's, GTK and WebKit warnings
    // included, so it goes to a file rather than between the results.
    const logPath = join(options.cache, `tauri-driver-${kind}.log`);
    const output = openSync(logPath, 'w');
    const driver = spawn(
      tauriDriverPath,
      ['--port', String(PORT), '--native-port', String(PORT + 1)],
      {
        env,
        stdio: ['ignore', output, output],
        // Its own process group, which stopTauriDriverTree ends as a whole.
        detached: process.platform !== 'win32'
      }
    );
    closeSync(output);
    try {
      // The first start creates the profile and seeds the starter notes.
      const first = await launch(exe);
      samples.push({
        start: 'first launch',
        ms: first.ms,
        totalMs: first.totalMs
      });
      log(kind, samples.at(-1)!);
      if (folder) await importFolder(first.browser, folder);
      await quit(first.browser, exe, profile);
      for (let run = 0; run < options.runs; run++) {
        clearWebviewCaches(profile);
        if (options.dropCaches) dropPageCache();
        const cold = await launch(exe);
        await quit(cold.browser, exe, profile);
        samples.push({ start: 'cold', ms: cold.ms, totalMs: cold.totalMs });
        log(kind, samples.at(-1)!);
        const warm = await launch(exe);
        await quit(warm.browser, exe, profile);
        samples.push({ start: 'warm', ms: warm.ms, totalMs: warm.totalMs });
        log(kind, samples.at(-1)!);
      }
    } finally {
      await stopTauriDriverTree(driver);
      rmSync(profile, { recursive: true, force: true });
    }
  }
  return results;
}

function log(kind: string, sample: Sample) {
  console.error(
    `[native ${kind}] ${sample.start}: ${sample.totalMs} ms from launch, ${sample.ms} ms in the page`
  );
}

/**
 * Starts the app through tauri-driver and waits for the file tree's first
 * frame. `totalMs` runs from asking the driver for a session, which starts
 * the process, to that frame; `ms` from the page's navigation start.
 */
async function launch(
  exe: string
): Promise<{ browser: Browser; ms: number; totalMs: number }> {
  const asked = Date.now();
  const browser = await remote({
    hostname: '127.0.0.1',
    port: PORT,
    // Closing the main window ends the session under the close call.
    logLevel: 'silent',
    connectionRetryTimeout: 180_000,
    connectionRetryCount: 3,
    capabilities: {
      'tauri:options': { application: exe }
    } as WebdriverIO.Capabilities
  });
  let mark: { origin: number; at: number } | null = null;
  await browser.waitUntil(
    async () => {
      mark = await browser.execute(() => {
        // TREE_SHOWN, written out: the script runs in the page.
        const entry = performance.getEntriesByName('mindstream:tree-shown')[0];
        return entry
          ? { origin: performance.timeOrigin, at: entry.startTime }
          : null;
      });
      return mark !== null;
    },
    { timeout: STEP_MS, interval: 100 }
  );
  const { origin, at } = mark!;
  return {
    browser,
    ms: Math.round(at),
    totalMs: Math.round(origin + at - asked)
  };
}

/** Closes the main window, which quits the app the way its close button does,
 * and waits until no process of it is left, WebKit's helpers included. */
async function quit(browser: Browser, exe: string, profile: string) {
  await browser
    .execute(() =>
      (
        window as unknown as {
          __TAURI_INTERNALS__: {
            invoke(cmd: string, args: unknown): Promise<unknown>;
          };
        }
      ).__TAURI_INTERNALS__.invoke('plugin:window|close', { label: 'main' })
    )
    .catch(() => {});
  await browser.deleteSession().catch(() => {});
  const deadline = Date.now() + 60_000;
  while (running(exe, profile)) {
    if (Date.now() > deadline)
      throw new Error(`${basename(exe)} still runs a minute after quitting`);
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
}

/**
 * Whether the app runs: on Linux any process started for `profile`, which
 * covers WebKit's web, network and GPU processes as well; they write to the
 * profile's caches until they exit. The drivers carry the same environment
 * and stay. Read-only: nothing here stops a process.
 */
function running(exe: string, profile: string): boolean {
  if (process.platform === 'win32') {
    const list = spawnSync(
      'tasklist',
      ['/FI', `IMAGENAME eq ${basename(exe)}`, '/NH'],
      { encoding: 'utf8' }
    ).stdout;
    return list.includes(basename(exe));
  }
  const marker = `\0MINDSTREAM_PROFILE_DIR=${profile}\0`;
  for (const pid of readdirSync('/proc')) {
    if (!/^\d+$/.test(pid)) continue;
    try {
      const program = basename(readlinkSync(`/proc/${pid}/exe`));
      if (program === 'tauri-driver' || program === 'WebKitWebDriver') continue;
      if (
        `\0${readFileSync(`/proc/${pid}/environ`, 'latin1')}`.includes(marker)
      )
        return true;
    } catch {
      /* gone, or not ours to read */
    }
  }
  return false;
}

async function importFolder(browser: Browser, folder: string) {
  console.error(`[native] importing ${folder}`);
  const click = (label: string, match: 'exact' | 'prefix' | 'aria') =>
    browser.waitUntil(
      () =>
        browser.execute(
          (text: string, how: string) => {
            const buttons = Array.from(document.querySelectorAll('button'));
            const button = buttons
              .filter((b) =>
                how === 'aria'
                  ? b.getAttribute('aria-label') === text
                  : how === 'prefix'
                    ? (b.textContent ?? '').trim().startsWith(text)
                    : (b.textContent ?? '').trim() === text
              )
              .at(-1);
            button?.click();
            return !!button;
          },
          label,
          match
        ),
      { timeout: 60_000, interval: 200 }
    );
  await click('Open settings', 'aria');
  await click('Data', 'prefix');
  await click('Import notes', 'exact');
  await click('Choose a folder', 'prefix');
  await click('Import', 'exact');
  await browser.waitUntil(
    () =>
      browser.execute(() =>
        Array.from(document.querySelectorAll('[role="alertdialog"]')).some(
          (d) => d.textContent?.includes('Import finished')
        )
      ),
    { timeout: STEP_MS, interval: 500 }
  );
  await browser.keys('Escape');
  await browser.keys('Escape');
  await browser.waitUntil(
    () =>
      browser.execute(
        (name: string) =>
          Array.from(
            document.querySelectorAll(
              '[role="group"][aria-label="File tree"] *'
            )
          ).some((e) => e.childElementCount === 0 && e.textContent === name),
        basename(folder)
      ),
    { timeout: STEP_MS, interval: 500 }
  );
}

/** What the WebView keeps between starts: its HTTP and code caches. */
function clearWebviewCaches(profile: string) {
  const env = webviewEnvironment(profile) as Record<string, string>;
  // WebView2's processes can hold a file a moment after the app quits.
  const gone = {
    recursive: true,
    force: true,
    maxRetries: 20,
    retryDelay: 250
  };
  if (process.platform === 'win32') {
    for (const cache of ['Cache', 'Code Cache', 'GPUCache'])
      rmSync(
        join(env.WEBVIEW2_USER_DATA_FOLDER, 'EBWebView', 'Default', cache),
        gone
      );
    return;
  }
  if (env.XDG_CACHE_HOME) rmSync(env.XDG_CACHE_HOME, gone);
}

/** Linux only, and only with passwordless sudo: the OS forgets the files it
 * cached, so the binary and the vault come from disk. */
function dropPageCache() {
  if (process.platform !== 'linux')
    throw new Error('--drop-caches works on Linux only');
  const result = spawnSync(
    'sudo',
    ['-n', 'sh', '-c', 'sync && echo 3 > /proc/sys/vm/drop_caches'],
    { stdio: 'inherit' }
  );
  if (result.status !== 0)
    throw new Error('--drop-caches needs passwordless sudo (sudo -n)');
}
