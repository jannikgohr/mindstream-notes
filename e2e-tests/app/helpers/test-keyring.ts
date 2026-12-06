import { spawn, type ChildProcess } from 'node:child_process';
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import type { Socket } from 'node:net';
import { join } from 'node:path';
import { createInterface } from 'node:readline';

let starting: Promise<void> | undefined;

function busConfig(socket: string) {
  return `<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path=${socket}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
`;
}

function firstLine(child: ChildProcess, what: string) {
  return new Promise<string>((resolve, reject) => {
    const lines = createInterface({ input: child.stdout! });
    lines.once('line', (line) => {
      lines.close();
      resolve(line);
    });
    child.once('error', reject);
    child.once('exit', (code) =>
      reject(new Error(`${what} exited with ${code} before it was ready`))
    );
  });
}

/**
 * Give this process and everything it spawns a keyring of its own: a private
 * session bus with a gnome-keyring-daemon whose files live in a temp dir.
 * Test sign-ins then never write to the login keyring, and the whole keyring
 * goes away when the process exits. Linux only; elsewhere a no-op.
 */
export function startTestKeyring() {
  if (process.platform !== 'linux') return Promise.resolve();
  starting ??= start();
  return starting;
}

async function start() {
  // Not tmpdir(): a long TMPDIR pushes the sockets past the 108-byte limit.
  const dir = mkdtempSync('/tmp/mindstream-keyring-');
  const control = join(dir, 'control');
  mkdirSync(control, { mode: 0o700 });
  writeFileSync(join(dir, 'bus.conf'), busConfig(join(dir, 'bus')));

  const children: ChildProcess[] = [];
  const stop = () => {
    for (const child of children.reverse()) child.kill('SIGTERM');
    rmSync(dir, { recursive: true, force: true });
  };
  process.once('exit', stop);

  try {
    const bus = spawn(
      'dbus-daemon',
      [
        `--config-file=${join(dir, 'bus.conf')}`,
        '--nofork',
        '--print-address=1'
      ],
      { stdio: ['ignore', 'pipe', 'inherit'] }
    );
    children.push(bus);
    const address = await firstLine(bus, 'dbus-daemon');
    // Neither daemon may keep the process alive; exit is what stops them.
    (bus.stdout as Socket).unref();
    bus.unref();
    const env = {
      ...process.env,
      DBUS_SESSION_BUS_ADDRESS: address,
      // HOME too: with a ~/.gnome2/keyrings the daemon ignores XDG_DATA_HOME.
      HOME: dir,
      XDG_DATA_HOME: join(dir, 'data')
    };

    const keyring = spawn(
      'gnome-keyring-daemon',
      [
        '--foreground',
        '--unlock',
        '--components=secrets',
        `--control-directory=${control}`
      ],
      { env, stdio: ['pipe', 'ignore', 'inherit'] }
    );
    children.push(keyring);
    keyring.unref();
    const spawnFailed = new Promise<never>((_, reject) =>
      keyring.once('error', reject)
    );
    keyring.stdin!.on('error', () => undefined);
    keyring.stdin!.end('mindstream-e2e');

    const wait = spawn(
      'gdbus',
      ['wait', '--session', '--timeout', '15', 'org.freedesktop.secrets'],
      { env, stdio: ['ignore', 'ignore', 'inherit'] }
    );
    const status = await Promise.race([
      spawnFailed,
      new Promise<number | null>((resolve, reject) => {
        wait.once('error', reject);
        wait.once('exit', resolve);
      })
    ]);
    if (status !== 0) {
      throw new Error('gnome-keyring-daemon never joined the test bus');
    }
    process.env.DBUS_SESSION_BUS_ADDRESS = address;
  } catch (error) {
    stop();
    process.off('exit', stop);
    starting = undefined;
    throw new Error(
      `Could not start the test keyring (needs dbus-daemon, gnome-keyring and gdbus): ${error instanceof Error ? error.message : error}`
    );
  }
}
