import { test } from 'node:test';
import assert from 'node:assert/strict';
import { desktopSystems, testPlan } from './ci-test-plan.mjs';

const pr = { event: 'pull_request', code: true, draft: false, labels: [] };

test('drafts keep code checks but defer E2E until ready', () => {
  const draft = testPlan({ ...pr, draft: true, collab: true });
  assert.equal(draft.code, true);
  assert.equal(draft.e2e, false);
  assert.equal(testPlan({ ...pr, action: 'ready_for_review' }).e2e, true);
});

test('ordinary PRs only run the single-client suite', () => {
  assert.deepEqual(testPlan(pr).suites, ['single']);
});

test('collaboration changes run each suite once', () => {
  const plan = testPlan({ ...pr, collab: true });
  assert.deepEqual(plan.suites, [
    'single',
    'multi',
    'multi-sharing',
    'multi-a2'
  ]);
});

test('docs-only changes skip E2E on PRs and main', () => {
  for (const event of ['pull_request', 'push']) {
    const plan = testPlan({ ...pr, event, code: false });
    assert.equal(plan.code, false);
    assert.equal(plan.e2e, false);
  }
});

test('manual and labeled runs override draft and docs gates', () => {
  for (const override of [
    { event: 'workflow_dispatch' },
    { action: 'labeled', label: 'ci:app-e2e', labels: ['ci:app-e2e'] }
  ]) {
    const plan = testPlan({ ...pr, draft: true, code: false, ...override });
    assert.equal(plan.code, true);
    assert.equal(plan.e2e, true);
    assert.equal(plan.suites.length, 4);
  }
});

test('unrelated labels do not rerun checks even with an existing override label', () => {
  const plan = testPlan({
    ...pr,
    action: 'labeled',
    label: 'bug',
    labels: ['ci:app-e2e', 'bug']
  });
  assert.equal(plan.code, false);
  assert.equal(plan.e2e, false);
});

test('main code pushes run every suite', () => {
  const plan = testPlan({ ...pr, event: 'push' });
  assert.equal(plan.e2e, true);
  assert.equal(plan.suites.length, 4);
});

test('the all-systems label reruns the checks', () => {
  const plan = testPlan({
    ...pr,
    action: 'labeled',
    label: 'ci:all-os',
    labels: ['ci:all-os']
  });
  assert.equal(plan.code, true);
  assert.deepEqual(plan.suites, ['single']);
});

const sources = {
  'src-tauri/src/sync/pull.rs': 'fn pull() {}',
  'src-tauri/src/file_lock.rs': '#[cfg(all(test, not(windows)))]\nmod tests {}',
  'src-tauri/src/tray.rs': 'if cfg!(target_os = "macos") {}',
  'src-tauri/scripts/tauri.mjs': "if (process.platform === 'win32') {}",
  'vite.config.ts': "target: process.env.TAURI_ENV_PLATFORM === 'windows'",
  'src-tauri/src/main.rs':
    '#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]'
};
const systems = (files, extra = {}) =>
  desktopSystems({
    event: 'pull_request',
    files,
    read: (file) => sources[file] ?? null,
    ...extra
  });

test('PRs without platform code run on Linux only', () => {
  assert.deepEqual(
    systems(['src-tauri/src/sync/pull.rs', 'src-tauri/src/removed.rs']),
    ['ubuntu-latest']
  );
});

test('PRs touching platform code or build config run on every system', () => {
  for (const file of [
    'src-tauri/src/file_lock.rs',
    'src-tauri/src/tray.rs',
    'src-tauri/scripts/tauri.mjs',
    'src-tauri/src/main.rs',
    'vite.config.ts',
    'plugin-sdk/typescript/package.json',
    'src-tauri/src/drawing/platform/windows.rs',
    'src-tauri/Cargo.lock',
    'pnpm-lock.yaml',
    'src-tauri/plugin-runtime/src/engine.rs'
  ]) {
    assert.equal(systems(['src-tauri/src/sync/pull.rs', file]).length, 3, file);
  }
});

test('main, manual runs and the all-systems label run every system', () => {
  for (const extra of [
    { event: 'push' },
    { event: 'workflow_dispatch' },
    { labels: ['ci:all-os'] }
  ]) {
    assert.equal(systems([], extra).length, 3);
  }
});
