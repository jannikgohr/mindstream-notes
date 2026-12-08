// The sync server, serving the browser app at its own origin as a deployed
// one does. It writes to the database `MINDSTREAM_TEST_DATABASE_URL` names;
// the tests keep out of each other's way with fresh account names.
import { spawn } from 'node:child_process';
import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { root, serverBinary } from './binaries.mjs';

const port = process.env.BROWSER_SYNC_PORT ?? '18171';
const server = spawn(
  serverBinary(),
  [
    '--listen',
    `127.0.0.1:${port}`,
    '--blob-dir',
    mkdtempSync(join(tmpdir(), 'mindstream-browser-sync-')),
    '--web-dir',
    join(root, '.output/build'),
    '--signup',
    'open',
    '--auth-rate-per-minute',
    '0',
    '--lookup-rate-per-minute',
    '0'
  ],
  {
    stdio: 'inherit',
    env: {
      ...process.env,
      MINDSTREAM_DATABASE_URL:
        process.env.MINDSTREAM_TEST_DATABASE_URL ??
        'postgres://mindstream:mindstream@127.0.0.1:15432/mindstream'
    }
  }
);
for (const signal of ['SIGINT', 'SIGTERM'])
  process.on(signal, () => server.kill(signal));
server.on('exit', (code) => process.exit(code ?? 1));
