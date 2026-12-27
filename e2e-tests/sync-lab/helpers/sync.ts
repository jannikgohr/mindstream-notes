// Devices sync only through step(): auto-sync is off and the connection is
// cut between steps, so a scenario decides who sees what and when.
import { waitForClientReady } from '../../app/helpers/harness.js';
import type { Account, Device } from '../lab.js';
import { log, pause } from './log.js';

export async function online<T>(d: Device, fn: () => Promise<T>): Promise<T> {
  d.online();
  try {
    return await fn();
  } finally {
    d.offline();
  }
}

/** Sign in, turn the sync timer off and go offline. */
export async function signIn(d: Device, account: Account) {
  await online(d, () =>
    d.invoke('etebase_login', {
      args: {
        server_type: 'self-hosted',
        server_url: d.serverUrl,
        username: account.username,
        password: account.password,
        code: null
      }
    })
  );
  // Offline before the reload: the window turns the sync timer on for a
  // session, and a sync it starts before the timer goes off again must find
  // no server, or the device syncs before its first step.
  await d.client.refresh();
  await waitForClientReady(d.client, `after sign-in:${d.name}`);
  const session = await d.invoke<{ username: string } | null>(
    'etebase_session'
  );
  if (session?.username !== account.username) {
    throw new Error(`${d.name}: signed in as ${session?.username}`);
  }
  await d.invoke('set_sync_schedule', {
    enabled: false,
    intervalSecs: 0,
    live: false
  });
  d.account = account;
}

export async function signOut(d: Device) {
  await online(d, () => d.invoke('etebase_logout'));
  if ((await d.invoke('etebase_session')) !== null) {
    throw new Error(`${d.name}: still signed in`);
  }
}

/** One sync of one device, online only while it runs. */
export async function step(d: Device) {
  const report = await online(d, () =>
    d.invoke<Record<string, unknown>>('sync_now')
  );
  log('sync', { device: d.name, report });
  return report;
}

/** `rounds` rounds of one sync per device, in the order given. */
export async function steps(devices: Device[], rounds = 1) {
  for (let r = 0; r < rounds; r++) for (const d of devices) await step(d);
}

/** Start a sync and cut the connection `ms` later, wherever it is. */
export async function cutSync(d: Device, ms: number) {
  d.online();
  const result = d.invoke('sync_now').then(
    (ok) => ({ ok }),
    (err: unknown) => ({ err: String(err).slice(0, 200) })
  );
  await pause(ms);
  d.offline();
  log('cut sync', { device: d.name, ms, result: await result });
}

/**
 * Moves between spaces are ordered by device time. All devices share this
 * machine's clock, so a short gap is enough to make one move clearly later.
 */
export const later = () => pause(1_200);
