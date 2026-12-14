/**
 * Start-time bench: how long the app takes to show its file tree, for the
 * web app and the desktop app, with an empty, a small and a large vault.
 *
 *   pnpm bench:startup [--target web|native] [--vaults empty,small,wiki]
 *     [--articles 20000] [--runs 5] [--skip-build] [--json out.json]
 *     web:    [--latency MS] [--kbps N] [--h2] [--headed]
 *     native: [--exe PATH] [--drop-caches]
 *
 * Every number is from the app's own `mindstream:tree-shown` performance
 * mark, which the file tree sets on the first frame after the vault's notes
 * loaded, so polling never adds to it.
 *
 * Vaults: `empty` is what a new user gets, the starter notes; `small` the
 * 28-note vault in ../fixtures/small-vault; `wiki` the Simple English
 * Wikipedia vault from ../wikipedia/make-vault.mjs (--articles of them).
 * Each is imported once through Settings → Data → Import notes, then the app
 * is started --runs times cold and warm.
 *
 * --target web (default) builds `pnpm build:browser`, serves it as the sync
 * server does (brotli, cache headers, 304s) and starts Chromium with a
 * persistent profile. It reports navigation start → tree:
 *   first visit  empty vault only: a fresh profile, nothing cached, the vault
 *                created on the way
 *   cold         the vault in place, the HTTP cache, code cache and service
 *                worker removed: a visit after the browser cleared its cache
 *   warm         everything kept: the service worker serves the app
 * with the KiB the server sent before the tree showed. --latency and --kbps
 * shape the link (per response and shared), and --h2 serves HTTP/2 over TLS,
 * as a server behind a reverse proxy does; over HTTP/1.1 a slow link queues
 * the app's chunks six at a time.
 *
 * --target native builds the desktop app with the shipped release profile and
 * the e2e test seams (`e2e-data-dir`), runs it with a data directory of its
 * own through tauri-driver (WebKitWebDriver on Linux, msedgedriver on
 * Windows) and reports launch → tree, and navigation start → tree:
 *   first launch  a new data directory, created on the way
 *   cold          the WebView's caches removed, and with --drop-caches
 *                 (Linux, passwordless sudo) the OS file cache too
 *   warm          started again right after quitting
 * On Linux without a display, run it under `xvfb-run -a`.
 */
import { spawnSync } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';
import type { Options, Sample, VaultKind } from './common.js';

const root = fileURLToPath(new URL('../../../', import.meta.url));

function run(command: string, args: string[], env = process.env): string {
  const result = spawnSync(command, args, {
    cwd: root,
    env,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'inherit'],
    shell: process.platform === 'win32' && command === 'pnpm'
  });
  if (result.status !== 0)
    throw new Error(
      `${command} ${args.join(' ')} exited with ${result.status}`
    );
  return result.stdout;
}

function median(values: number[]): number {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.floor((sorted.length - 1) / 2)];
}

async function main() {
  const { values } = parseArgs({
    options: {
      target: { type: 'string', default: 'web' },
      vaults: { type: 'string', default: 'empty,small,wiki' },
      articles: { type: 'string', default: '20000' },
      runs: { type: 'string', default: '5' },
      'skip-build': { type: 'boolean', default: false },
      json: { type: 'string' },
      latency: { type: 'string', default: '0' },
      kbps: { type: 'string', default: '0' },
      h2: { type: 'boolean', default: false },
      headed: { type: 'boolean', default: false },
      exe: { type: 'string' },
      'drop-caches': { type: 'boolean', default: false }
    }
  });
  const target = values.target;
  if (target !== 'web' && target !== 'native')
    throw new Error('--target is web or native');
  const kinds = values.vaults.split(',') as VaultKind[];
  for (const kind of kinds)
    if (!['empty', 'small', 'wiki'].includes(kind))
      throw new Error(`Unknown vault ${kind}: use empty, small or wiki`);
  const options: Options = {
    runs: Number(values.runs),
    // Not /tmp, which may be memory, and the wiki vault's profile is large.
    cache: join(homedir(), '.cache', 'mindstream-perf', 'startup'),
    link: { latencyMs: Number(values.latency), kbps: Number(values.kbps) },
    h2: values.h2,
    headed: values.headed,
    dropCaches: values['drop-caches']
  };
  mkdirSync(options.cache, { recursive: true });

  const vaults = kinds.map((kind) => ({
    kind,
    folder:
      kind === 'empty'
        ? undefined
        : kind === 'small'
          ? join(root, 'e2e-tests/perf/fixtures/small-vault')
          : run(process.execPath, [
              join(root, 'e2e-tests/perf/wikipedia/make-vault.mjs'),
              '--articles',
              values.articles
            ])
              .trim()
              .split('\n')
              .at(-1)!
  }));

  let results: Record<string, Sample[]>;
  if (target === 'web') {
    if (!values['skip-build']) run('pnpm', ['build:browser']);
    const { benchWeb } = await import('./web.js');
    results = await benchWeb(options, vaults, join(root, '.output/build'));
  } else {
    const { appBinary, assertAppBinaryReady } =
      await import('../../app/helpers/preflight.js');
    const exe = values.exe ?? appBinary;
    if (!values['skip-build'])
      run(
        process.execPath,
        [
          join(root, 'node_modules/tsx/dist/cli.mjs'),
          'e2e-tests/app/helpers/build-app.ts'
        ],
        { ...process.env, MINDSTREAM_E2E_PRODUCTION_PROFILE: '1' }
      );
    assertAppBinaryReady(exe);
    const { benchNative } = await import('./native.js');
    results = await benchNative(options, vaults, exe);
  }

  const summary: Record<string, Record<string, number>> = {};
  for (const [kind, samples] of Object.entries(results)) {
    summary[kind] = {};
    for (const start of new Set(samples.map((s) => s.start))) {
      const of = samples.filter((s) => s.start === start);
      summary[kind][start] = median(of.map((s) => s.totalMs ?? s.ms));
    }
  }
  console.log(
    `\n${target}: median ms to the file tree, over ${options.runs} runs`
  );
  console.table(summary);
  if (values.json) {
    mkdirSync(dirname(values.json), { recursive: true });
    writeFileSync(
      values.json,
      JSON.stringify(
        {
          target,
          platform: process.platform,
          link: options.link,
          h2: options.h2,
          articles: Number(values.articles),
          summary,
          results
        },
        null,
        2
      )
    );
  }
}

await main();
