/**
 * Real app instances ("devices") against the test server: launch them through
 * tauri-driver, put each behind its own cuttable proxy, restart them on the
 * same data and read their SQLite read-only.
 */
import { spawn, type ChildProcess } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import {
  copyFileSync,
  createWriteStream,
  mkdirSync,
  readdirSync,
  statSync
} from 'node:fs';
import net from 'node:net';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { remote } from 'webdriverio';
import { signupAccount, type TestAccount } from '../app/helpers/accounts.js';
import { waitForClientReady } from '../app/helpers/harness.js';
import { appBinary, tauriDriverPath } from '../app/helpers/preflight.js';
import { startTestKeyring } from '../app/helpers/test-keyring.js';
import { webviewEnvironment } from '../app/helpers/worker-isolation.js';

export const APP = process.env.SYNC_LAB_APP ?? appBinary;
export const BACKEND = process.env.SYNC_LAB_BACKEND ?? 'http://localhost:18080';
export const PORT_BASE = Number(process.env.SYNC_LAB_PORT_BASE ?? 5300);

export type Account = TestAccount;

/** A fresh account on the test server. */
export async function newAccount(tag: string): Promise<Account> {
  const token = `${Date.now().toString(36)}${randomBytes(3).toString('hex')}`;
  const account = {
    username: `sl-${tag}-${token}`,
    email: `sl-${tag}-${token}@lab.local`,
    password: `lab-${token}-passphrase`
  };
  await signupAccount(BACKEND, account);
  return account;
}

export interface Device {
  name: string;
  readonly client: WebdriverIO.Browser;
  profileDir: string;
  /** The server URL to sign in with: this device's own proxy. */
  serverUrl: string;
  /** The account it is signed in to, set by the sign-in helper. */
  account: Account | null;
  /** Cut the device off the server: open connections drop, new ones fail. */
  offline(): void;
  online(): void;
  invoke<T = unknown>(cmd: string, args?: Record<string, unknown>): Promise<T>;
  query<T = Record<string, unknown>>(sql: string, ...params: unknown[]): T[];
  /** Quit the app and launch it again on the same data. */
  restart(): Promise<void>;
}

interface Started {
  driver: ChildProcess;
  device: Device;
  proxy: net.Server;
  close(): void;
}

const started: Started[] = [];

function proxyTo(target: URL, port: number) {
  let cut = false;
  const sockets = new Set<net.Socket>();
  const server = net.createServer((inbound) => {
    if (cut) return inbound.destroy();
    const outbound = net.connect(Number(target.port || 80), target.hostname);
    for (const socket of [inbound, outbound]) {
      sockets.add(socket);
      socket.on('close', () => sockets.delete(socket));
      socket.on('error', () => socket.destroy());
    }
    inbound.pipe(outbound).pipe(inbound);
  });
  server.listen(port, '127.0.0.1');
  return {
    server,
    offline() {
      cut = true;
      for (const socket of sockets) socket.destroy();
    },
    online() {
      cut = false;
    }
  };
}

function findDb(dir: string): string | undefined {
  for (const entry of readdirSync(dir)) {
    const path = join(dir, entry);
    const stat = statSync(path, { throwIfNoEntry: false });
    if (!stat) continue;
    if (stat.isDirectory()) {
      const found = findDb(path);
      if (found) return found;
    } else if (entry === 'mindstream.db' || /^vault.*\.db$/.test(entry)) {
      return path;
    }
  }
  return undefined;
}

/** Wait out the 0.4 import screen and leave it with Continue. */
async function passImport(client: WebdriverIO.Browser) {
  await client.waitUntil(
    () =>
      client.execute(() => {
        const button = Array.from(document.querySelectorAll('button')).find(
          (b) => b.textContent?.trim() === 'Continue'
        );
        button?.click();
        return !!button;
      }),
    { timeout: 180_000, interval: 200 }
  );
}

async function session(port: number, imports = false) {
  const client = await remote({
    hostname: '127.0.0.1',
    port,
    logLevel: 'error',
    connectionRetryTimeout: 180_000,
    connectionRetryCount: 60,
    capabilities: {
      'tauri:options': { application: APP }
    } as WebdriverIO.Capabilities
  });
  if (imports) await passImport(client);
  await waitForClientReady(client, `start:${port}`);
  return client;
}

/**
 * Launch one device. Slot `i` takes ports PORT_BASE + 10*i to +2 (driver,
 * native driver, proxy). Its profile lives in `runDir/<name>`. With
 * `database`, it starts on a copy of that file, which a 0.4 build wrote.
 */
export async function startDevice(
  name: string,
  slot: number,
  runDir: string,
  database?: string
): Promise<Device> {
  await startTestKeyring();
  const port = PORT_BASE + 10 * slot;
  const profileDir = join(runDir, name);
  mkdirSync(join(profileDir, 'dict'), { recursive: true });
  if (database) copyFileSync(database, join(profileDir, 'mindstream.db'));
  const env = {
    ...process.env,
    MINDSTREAM_PROFILE_DIR: profileDir,
    MINDSTREAM_ROOT_DIR: join(profileDir, '.app-root'),
    // Names the device's keyring slot; the port base keeps two labs apart.
    MINDSTREAM_PROFILE_ID: `sync-lab-${PORT_BASE}-${name}`,
    MINDSTREAM_DICTIONARY_DIR: join(profileDir, 'dict'),
    ...webviewEnvironment(profileDir)
  };
  const driver = spawn(
    tauriDriverPath,
    ['--port', String(port), '--native-port', String(port + 1)],
    { env, stdio: ['ignore', 'pipe', 'pipe'], detached: true }
  );
  const driverLog = createWriteStream(join(runDir, `${name}.driver.log`), {
    flags: 'a'
  });
  driver.stdout!.pipe(driverLog);
  driver.stderr!.pipe(driverLog);
  const proxy = proxyTo(new URL(BACKEND), port + 2);
  const entry: Started = {
    driver,
    proxy: proxy.server,
    device: undefined as unknown as Device,
    close: () => undefined
  };
  started.push(entry);

  let client = await session(port, !!database);
  let db: DatabaseSync | undefined;
  const closeDb = () => {
    db?.close();
    db = undefined;
  };
  const device: Device = {
    name,
    get client() {
      return client;
    },
    profileDir,
    serverUrl: `http://127.0.0.1:${port + 2}`,
    account: null,
    offline: proxy.offline,
    online: proxy.online,
    async invoke(cmd, args = {}) {
      const result = (await client.executeAsync(
        (
          command: string,
          commandArgs: Record<string, unknown>,
          done: (value: unknown) => void
        ) => {
          const tauri = window as unknown as {
            __TAURI_INTERNALS__: {
              invoke(c: string, a: unknown): Promise<unknown>;
            };
          };
          tauri.__TAURI_INTERNALS__.invoke(command, commandArgs).then(
            (ok) => done({ ok }),
            (err: unknown) => done({ err: String(JSON.stringify(err)) })
          );
        },
        cmd,
        args
      )) as { ok?: unknown; err?: string };
      if (result.err !== undefined) throw new Error(`${cmd}: ${result.err}`);
      return result.ok as never;
    },
    query(sql, ...params) {
      if (!db) {
        const path = findDb(profileDir);
        if (!path) throw new Error(`no database under ${profileDir} yet`);
        db = new DatabaseSync(path, { readOnly: true });
      }
      return db.prepare(sql).all(...(params as never[])) as never;
    },
    async restart() {
      closeDb();
      await client.deleteSession().catch(() => undefined);
      client = await session(port);
    }
  };
  entry.device = device;
  entry.close = closeDb;
  return device;
}

function killGroup(driver: ChildProcess) {
  try {
    if (driver.pid) process.kill(-driver.pid, 'SIGTERM');
  } catch {
    driver.kill('SIGTERM');
  }
}

/** Quit every app, driver and proxy this process started. */
export async function stopAll() {
  for (const { driver, device, proxy, close } of started.splice(0)) {
    close();
    if (device) {
      await Promise.race([
        device.client.deleteSession().catch(() => undefined),
        new Promise((resolve) => setTimeout(resolve, 15_000))
      ]);
    }
    const exited =
      driver.exitCode !== null || driver.signalCode !== null
        ? Promise.resolve()
        : new Promise((resolve) => driver.once('exit', resolve));
    killGroup(driver);
    await Promise.race([
      exited,
      new Promise((resolve) => setTimeout(resolve, 10_000))
    ]);
    proxy.close();
  }
}

// A scenario that throws or is interrupted must not leave apps running.
process.on('exit', () => started.forEach(({ driver }) => killGroup(driver)));
for (const signal of ['SIGINT', 'SIGTERM', 'SIGHUP'] as const) {
  process.on(signal, () => process.exit(130));
}
