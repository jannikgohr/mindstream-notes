// Build the Typst compiler the browser runs in place of the `typst` binary
// into `.output/typst-wasm`, where `typst-compiler.mjs` picks it up.
import { spawnSync } from 'node:child_process';
import { mkdirSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../../', import.meta.url));
function run(command, args, options = {}) {
  const result = spawnSync(command, args, {
    cwd: root,
    stdio: 'inherit',
    ...options
  });
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
  return result;
}
run('cargo', [
  'build',
  '--locked',
  '--manifest-path',
  'src-tauri/Cargo.toml',
  '-p',
  'mindstream-typst-wasm',
  '--target',
  'wasm32-unknown-unknown',
  '--release'
]);
const metadata = run(
  'cargo',
  [
    'metadata',
    '--locked',
    '--manifest-path',
    'src-tauri/Cargo.toml',
    '--no-deps',
    '--format-version',
    '1'
  ],
  { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] }
);
const target = JSON.parse(metadata.stdout).target_directory;
const output = resolve(root, '.output/typst-wasm');
mkdirSync(output, { recursive: true });
run('wasm-bindgen', [
  resolve(target, 'wasm32-unknown-unknown/release/mindstream_typst_wasm.wasm'),
  '--target',
  'web',
  '--out-dir',
  output,
  '--out-name',
  'typst'
]);
