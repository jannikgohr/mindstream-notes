// Build what the browser sync suite runs: the sync server, a native client
// made from the app's own sync engine, and the browser app the server hosts.
import { spawnSync } from 'node:child_process';
import { root } from './binaries.mjs';

function run(command, args) {
  const result = spawnSync(command, args, {
    cwd: root,
    stdio: 'inherit',
    // The suite never opens a Typst document.
    env: { ...process.env, MINDSTREAM_TYPST_COMPILER: 'off' }
  });
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
}

run('cargo', [
  'build',
  '--locked',
  '--manifest-path',
  'backend/server/Cargo.toml'
]);
run('cargo', [
  'build',
  '--locked',
  '--manifest-path',
  'src-tauri/Cargo.toml',
  '-p',
  'mindstream-sync-core',
  '--example',
  'native_client'
]);
run('pnpm', ['build:browser']);
