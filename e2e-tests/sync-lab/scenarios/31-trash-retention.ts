// How long trash is kept belongs to the account. a keeps its trash forever, b
// is a new device that never chose. Both hold notes trashed 40 days ago.
//   Expect b to purge nothing, and to show Forever.
//   b signs out and sets 30 days: expect it to purge nothing, and to show
//   Forever again once it is signed in.
//   a sets 30 days: expect both to purge what is older, and only that.
//   Both change the value while offline, a to 90 and b to 7, and a syncs
//   first: expect b to give in, show 90 and keep a note trashed 20 days ago.
import { DatabaseSync } from 'node:sqlite';
import { findDb, PORT_BASE, type Device } from '../lab.js';
import { createNote, trash } from '../helpers/data.js';
import { notes } from '../helpers/read.js';
import { scenario } from '../helpers/scenario.js';
import { signIn, signOut, step, steps } from '../helpers/sync.js';

const DAY = 86_400_000;
const SETTING = 'data.trashRetentionDays';

const vault = (d: Device) => `sync-lab-${PORT_BASE}-${d.name}`;

async function setting(d: Device) {
  const { values } = await d.invoke<{ values: Record<string, unknown> }>(
    'load_ui_settings',
    { expectedVaultId: vault(d) }
  );
  return values[SETTING] ?? 'never set';
}

function until(d: Device, what: string, fn: () => Promise<boolean> | boolean) {
  return d.client.waitUntil(async () => fn(), {
    timeout: 20_000,
    timeoutMsg: `${d.name}: ${what}`
  });
}

type Value = '7' | '30' | '90' | 'forever';

const set = (d: Device, value: Value) =>
  d.invoke('patch_ui_setting', {
    expectedVaultId: vault(d),
    id: SETTING,
    value,
    remove: false
  });

/** Choose in the settings, and wait until the app has taken note of it. */
async function choose(d: Device, value: Value) {
  await set(d, value);
  const days = value === 'forever' ? 0 : Number(value);
  await until(
    d,
    `${value} was not taken for the account`,
    () =>
      d.query('SELECT 1 FROM trash_retention WHERE pick = ?', days).length > 0
  );
}

/** A note trashed `days` ago. The next sync sends the date. */
async function oldTrash(d: Device, title: string, days: number) {
  const id = await createNote(d, title, null);
  await trash(d, id);
  const db = new DatabaseSync(findDb(d.profileDir)!);
  db.exec('PRAGMA busy_timeout = 10000');
  db.function('nfc', (text) => String(text).normalize('NFC'));
  db.prepare(
    `UPDATE notes SET trashed_at = ?1, modified = ?1, moved_at = ?1, rev = rev + 1
      WHERE id = ?2`
  ).run(Date.now() - days * DAY, id);
  db.close();
}

const held = (d: Device) =>
  notes(d)
    .map((n) => n.title)
    .join(', ');

await scenario(
  { devices: { a: 'owner', b: 'owner' } },
  async ({ d: { a, b }, accounts, problems }) => {
    const check = (ok: boolean, what: string) => {
      if (!ok) problems.push(what);
    };
    const all = 'SL 40 days, SL 60 days, SL yesterday';
    await choose(a, 'forever');
    await oldTrash(a, 'SL 40 days', 40);
    await oldTrash(a, 'SL 60 days', 60);
    await oldTrash(a, 'SL yesterday', 1);
    await step(a);
    await step(b);

    // The same call the window makes at each start, with b's own setting.
    const swept = await b.invoke<number>('sweep_trash_retention', { days: 30 });
    check(swept === 0, `b purged ${swept} notes that a keeps forever`);
    await b.restart();
    await steps([b, a, b]);
    for (const d of [a, b])
      check(held(d) === all, `${d.name} holds only: ${held(d)}`);
    if (problems.length) return { notes: [] };
    await until(b, 'does not show Forever', async () => {
      return (await setting(b)) === 'forever';
    });

    // What b deleted while signed out would go from the account afterwards.
    await signOut(b);
    await set(b, '30');
    await b.restart();
    const alone = await b.invoke<number>('sweep_trash_retention', { days: 30 });
    check(alone === 0, `b purged ${alone} notes while signed out`);
    await signIn(b, accounts.owner);
    await steps([b, a, b]);
    for (const d of [a, b])
      check(held(d) === all, `${d.name} holds after signing in: ${held(d)}`);
    if (problems.length) return { notes: [] };

    await choose(a, '30');
    await step(a);
    await step(b);
    for (const d of [a, b])
      await until(
        d,
        'kept what is older than 30 days',
        () => held(d) === 'SL yesterday'
      );

    await oldTrash(a, 'SL 20 days', 20);
    await steps([a, b]);
    await choose(a, '90');
    await choose(b, '7');
    await steps([a, b]);
    await until(b, 'does not show 90', async () => (await setting(b)) === '90');
    await b.restart();
    await steps([b, a, b]);

    return {
      notes: ['SL yesterday', 'SL 20 days'].map((title) => ({
        title,
        at: '/ [trashed]'
      }))
    };
  }
);
