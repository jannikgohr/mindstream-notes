// Rust coverage via cargo-llvm-cov, with a shared ignore-regex.
//
// Invoked from the `test:coverage:rust` npm script and the CI coverage job
// so the in-scope file set stays identical everywhere.
// Spawns cargo with an argv array (no shell) so the regex's |()$ characters
// don't need platform-specific quoting.
//
// Scope mirrors the frontend's coverage scoping (vitest.config.ts): the
// unit metric covers the *logic* layer. Excluded files are integration /
// IPC / UI surfaces proven by e2e and manual testing rather than unit
// tests — Tauri entry/builder glue (lib, main), the system tray and native
// menu UI, global-shortcut + desktop-settings + drawing command shims, the
// PDF render pipeline, backup file orchestration, the Etebase network sync
// engine (sync orchestration/apply/push/pull) and collection-sharing command
// layer (sharing) and network/keyring auth (auth/mod), the supervised
// multi-vault runtime (vault_supervisor: window/tray/quit/handoff
// orchestration against a live Tauri app, exercised by the app-e2e suites)
// and its coordinator OS glue (autostart login registration, signed-update
// installation, cross-process revival leases, window-state views), the
// worker's main-thread window glue (worker_shutdown close orchestration,
// update_windows snapshot/restore), plus the trivial system/error/i18n/path
// shims and the migration runner. The pure helpers in these files still have unit tests
// that run (worker_shutdown's close book, for one); they're just not part of
// the line-coverage denominator.
// The Linux adapter in tray/linux_menu.rs stays in the measured set: its
// native test runs under a virtual display in coverage builds.

import { spawnSync } from 'node:child_process';
import { mkdirSync, readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const GATE = 80;

const IGNORE_REGEX = [
  'sync[/\\\\](mod|repair|scheduler|scopes|collab_room|collections|local_rows|payloads|pull|push)\\.rs$',
  'sync[/\\\\]apply[/\\\\]',
  'sharing[/\\\\]',
  'backup[/\\\\]',
  'auth[/\\\\]mod\\.rs$',
  'host[/\\\\]src[/\\\\](session|keyring)\\.rs$',
  'drawing[/\\\\]mod\\.rs$',
  '(tray|native_menu|hotkeys|desktop_settings|save_dialog|system|error|i18n|paths)\\.rs$',
  '(vault_supervisor|vault_window_state)\\.rs$',
  '(worker_shutdown|update_windows)\\.rs$',
  'coordinator_(autostart|updater|revival)\\.rs$',
  '(lib|main)\\.rs$',
  'migrations\\.rs$'
].join('|');

const srcTauri = path.resolve(fileURLToPath(new URL('..', import.meta.url)));

// Extra args from the caller (e.g. `--lcov --output-path lcov.info` in CI,
// or `--summary-only` locally). Default to a text summary.
const passthrough = process.argv.slice(2);
const reportArgs = passthrough.length > 0 ? passthrough : ['--summary-only'];
const outputPathIndex = reportArgs.indexOf('--output-path');
if (outputPathIndex !== -1 && reportArgs[outputPathIndex + 1]) {
  mkdirSync(
    path.dirname(path.resolve(srcTauri, reportArgs[outputPathIndex + 1])),
    {
      recursive: true
    }
  );
}

// The report is about the app, which the host crate is part of. The other
// default members run their tests here and are not in the numbers; the rest
// are tested by another step of test.yml.
const TESTED_ONLY = ['plugin-runtime', 'storage-core', 'sync-core', 'ink'];
const TESTED_ELSEWHERE = [
  'cli',
  'plugin-fixtures',
  'browser-wasm',
  'browser-import-wasm',
  'typst-wasm'
];
const without = (flag, crates) =>
  crates.flatMap((crate) => [flag, `mindstream-${crate}`]);

const args = [
  'llvm-cov',
  '--locked',
  '--workspace',
  ...without('--exclude-from-report', TESTED_ONLY),
  ...without('--exclude', TESTED_ELSEWHERE),
  '--fail-under-lines',
  String(GATE),
  '--ignore-filename-regex',
  IGNORE_REGEX,
  ...reportArgs
];

// Native GTK tray tests run in the coverage suite. Give headless Linux runs
// a display while leaving existing desktop sessions and other OSes alone.
const headlessLinux = process.platform === 'linux' && !process.env.DISPLAY;
const result = spawnSync(
  headlessLinux ? 'xvfb-run' : 'cargo',
  headlessLinux ? ['-a', 'dbus-run-session', '--', 'cargo', ...args] : args,
  {
    cwd: srcTauri,
    // Keep instrumented Pulley tests serial under the production deadlines.
    env: { ...process.env, RUST_TEST_THREADS: '1' },
    stdio: 'inherit',
    shell: false
  }
);
if (result.error) {
  console.error(result.error.message);
}

// `--lcov` prints no summary, so a threshold failure exits 1 with nothing in
// the log saying what the percentage was. Parse the report we just wrote and
// print the total — no test re-run, same in-scope set by construction. The gate
// adds up LLVM's own per-file totals (LF, LH). They count a line once for each
// function on it, so counting the DA lines gives another number.
if (result.status === 0 || result.status === 1) {
  const lcovIndex = reportArgs.indexOf('--lcov');
  if (
    lcovIndex !== -1 &&
    outputPathIndex !== -1 &&
    reportArgs[outputPathIndex + 1]
  ) {
    try {
      const lcov = readFileSync(
        path.resolve(srcTauri, reportArgs[outputPathIndex + 1]),
        'utf8'
      );
      let found = 0;
      let hit = 0;
      for (const [, kind, count] of lcov.matchAll(/^(LF|LH):(\d+)/gm)) {
        if (kind === 'LF') found += Number(count);
        else hit += Number(count);
      }
      const pct = found === 0 ? 0 : (100 * hit) / found;
      const spare = hit - Math.ceil((found * GATE) / 100);
      console.log(
        `Rust line coverage: ${pct.toFixed(3)}% (${hit}/${found}), ` +
          `${Math.abs(spare)} lines ${spare < 0 ? 'under' : 'over'} the gate of ${GATE}%`
      );
    } catch {
      // Reporting is best-effort; the gate exit status is what matters.
    }
  }
}

process.exit(result.status ?? 1);
