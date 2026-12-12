import { appendFileSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

/** Labels that rerun the checks when added. Any other label is ignored. */
export const RERUN_LABELS = ['ci:app-e2e', 'ci:all-os'];

// Linux stays on 24.04 until we move on purpose: on 26.04 runners apt-get
// update fails on a Microsoft source that answers 403.
const LINUX = ['ubuntu-24.04'];
const ALL_SYSTEMS = ['ubuntu-24.04', 'windows-latest', 'macos-latest'];

// Changes that can act differently per system without naming one: dependency
// and build configuration, the plugin runtime, whose interpreter budgets are
// measured per system, and files named for a system, which a `#[cfg] mod` in
// their parent may compile on that system alone.
const PLATFORM_PATHS = [
  /(^|[/_.-])(windows|macos|darwin|win32)([/_.-]|$)/i,
  /(^|\/)Cargo\.(toml|lock)$/,
  /(^|\/)(package\.json|pnpm-lock\.yaml|pnpm-workspace\.yaml)$/,
  /^\.github\/workflows\/test\.yml$/,
  /^src-tauri\/(build\.rs|tauri[^/]*\.json)$/,
  /^src-tauri\/plugin-runtime\//
];
const PLATFORM_CODE =
  /\bcfg(?:_attr)?!?\([^)]*\b(?:target_os|target_family|windows|unix)\b|\bwindows_subsystem\b|process\.platform|TAURI_ENV_PLATFORM|\bos\.platform\(/;

/**
 * The desktop systems the js, rust and plugin-runtime jobs run on.
 *
 * Pull requests run on Linux unless a changed file is platform code, judged by
 * what the file says rather than a list of paths, so new platform code is
 * picked up without anyone remembering to list it. Pushes to main, manual runs
 * and the `ci:all-os` label run all three.
 */
export function desktopSystems({ event, labels = [], files = [], read }) {
  if (event !== 'pull_request' || labels.includes('ci:all-os')) {
    return ALL_SYSTEMS;
  }
  const platform = files.some(
    (file) =>
      PLATFORM_PATHS.some((path) => path.test(file)) ||
      PLATFORM_CODE.test(read(file) ?? '')
  );
  return platform ? ALL_SYSTEMS : LINUX;
}

function readChanged(file) {
  try {
    return readFileSync(file, 'utf8');
  } catch {
    // Deleted in this change.
    return null;
  }
}

/**
 * Select checks without starting browsers or building the app.
 *
 * `skip` is set for a PR that is a draft now, or whose head has moved past
 * this run. A draft runs none of the checks, whatever its labels say: marking
 * it ready runs them once, with the labels the PR has by then.
 */
export function testPlan({
  event,
  action,
  label,
  labels = [],
  skip,
  code,
  server,
  syncServer,
  collab
}) {
  const idle =
    event === 'pull_request' &&
    (skip || (action === 'labeled' && !RERUN_LABELS.includes(label)));
  const force = event === 'workflow_dispatch' || labels.includes('ci:app-e2e');
  const suites = ['single'];
  if (force || event === 'push' || collab) {
    suites.push('multi', 'multi-sharing', 'multi-a2');
  }
  return {
    code: !idle && (force || code),
    server: !idle && (event === 'workflow_dispatch' || server),
    syncServer:
      !idle &&
      (event === 'workflow_dispatch' ||
        (event === 'push' && code) ||
        syncServer),
    suites
  };
}

if (
  process.argv[1] &&
  resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  const env = process.env;
  const labels = JSON.parse(env.LABELS || 'null') ?? [];
  const plan = testPlan({
    event: env.EVENT,
    action: env.ACTION,
    label: env.LABEL,
    labels,
    skip: env.SKIP === 'true',
    code: env.CODE === 'true',
    server: env.SERVER === 'true',
    syncServer: env.SYNC_SERVER === 'true',
    collab: env.COLLAB === 'true'
  });
  appendFileSync(
    env.GITHUB_OUTPUT,
    `code=${plan.code}\nserver=${plan.server}\nsync_server=${plan.syncServer}\nlist=${JSON.stringify(plan.suites)}\n`
  );
  const systems = desktopSystems({
    event: env.EVENT,
    labels,
    files: JSON.parse(env.FILES || 'null') ?? [],
    read: readChanged
  });
  appendFileSync(env.GITHUB_OUTPUT, `os=${JSON.stringify(systems)}\n`);
}
