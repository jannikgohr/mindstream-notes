import { spawnSync } from 'node:child_process';
import { mkdirSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../../', import.meta.url));
function run(command, args) {
  const result = spawnSync(command, args, { cwd: root, stdio: 'inherit' });
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
}
const cli = spawnSync('wasm-bindgen', ['--version'], { encoding: 'utf8' });
if (cli.error || cli.stdout.trim() !== 'wasm-bindgen 0.2.126') {
  throw new Error(
    'Install wasm-bindgen-cli 0.2.126: cargo install wasm-bindgen-cli --version 0.2.126 --locked'
  );
}
const crates = [
  {
    pkg: 'mindstream-browser-wasm',
    bin: 'mindstream_browser_wasm',
    out: 'storage',
    features: []
  },
  {
    pkg: 'mindstream-browser-wasm',
    bin: 'mindstream_browser_wasm',
    out: 'storage-sync',
    features: ['sync']
  },
  {
    pkg: 'mindstream-browser-import-wasm',
    bin: 'mindstream_browser_import_wasm',
    out: 'import',
    features: []
  }
];
const metadata = spawnSync(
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
  { cwd: root, encoding: 'utf8' }
);
if (metadata.error) throw metadata.error;
if (metadata.status !== 0) {
  process.stderr.write(metadata.stderr);
  process.exit(metadata.status ?? 1);
}
const target = JSON.parse(metadata.stdout).target_directory;
const output = resolve(root, 'static/browser-wasm');
mkdirSync(output, { recursive: true });
// Build each module separately so Cargo does not unify optional `sync` or
// `import` features into the startup `storage` module.
for (const { pkg, bin, out, features } of crates) {
  run('cargo', [
    'build',
    '--locked',
    '--manifest-path',
    'src-tauri/Cargo.toml',
    '-p',
    pkg,
    ...(features.length ? ['--features', features.join(',')] : []),
    '--target',
    'wasm32-unknown-unknown',
    '--profile',
    'wasm-release'
  ]);
  run('wasm-bindgen', [
    resolve(target, `wasm32-unknown-unknown/wasm-release/${bin}.wasm`),
    '--target',
    'web',
    '--out-dir',
    output,
    '--out-name',
    out
  ]);
}
