// Where Cargo puts the sync server and the native client, wherever the
// target directories are.
import { spawnSync } from 'node:child_process';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

export const root = fileURLToPath(new URL('../../', import.meta.url));

function targetDirectory(manifest) {
  const metadata = spawnSync(
    'cargo',
    [
      'metadata',
      '--locked',
      '--no-deps',
      '--format-version',
      '1',
      '--manifest-path',
      manifest
    ],
    { cwd: root, encoding: 'utf8' }
  );
  if (metadata.status !== 0) throw new Error(metadata.stderr);
  return JSON.parse(metadata.stdout).target_directory;
}

export function serverBinary() {
  return join(
    targetDirectory('backend/server/Cargo.toml'),
    'debug',
    'mindstream-server'
  );
}

export function nativeClient() {
  return join(
    targetDirectory('src-tauri/Cargo.toml'),
    'debug',
    'examples',
    'native_client'
  );
}
