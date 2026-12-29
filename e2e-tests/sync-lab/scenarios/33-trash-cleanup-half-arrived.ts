// The clean-up of the trash runs on a device that has only a part of what is
// in an old folder. The account keeps its trash for 30 days. a trashed the
// folder F with 120 notes 40 days ago. b has synced since it started, so its
// clean-up may delete, and its next sync is cut off once 20 of the notes are
// there.
//   Expect b's clean-up to purge nothing then, and F to go with all its notes
//   after a sync that runs through. No note may end at the top.
import { DatabaseSync } from 'node:sqlite';
import { findDb, type Device } from '../lab.js';
import { createFolder, createNote, trash } from '../helpers/data.js';
import { notes } from '../helpers/read.js';
import { scenario } from '../helpers/scenario.js';
import { step, steps } from '../helpers/sync.js';

const COUNT = 120;
const sweep = (d: Device) =>
  d.invoke<number>('sweep_trash_retention', { days: 30 });

await scenario(
  { devices: { a: 'owner', b: 'owner' } },
  async ({ d: { a, b }, problems }) => {
    await steps([a, b]);
    const f = await createFolder(a, 'SL F');
    for (let i = 0; i < COUNT; i++) await createNote(a, `SL ${i}`, f);
    await trash(a, f, 'folder');
    const db = new DatabaseSync(findDb(a.profileDir)!);
    db.exec('PRAGMA busy_timeout = 10000');
    db.prepare(
      `UPDATE collections SET trashed_at = ?1, modified = ?1, moved_at = ?1, rev = rev + 1
        WHERE id = ?2`
    ).run(Date.now() - 40 * 86_400_000, f);
    db.close();
    await step(a);

    // Cut b off half way.
    b.online();
    const cut = b.invoke('sync_now').then(
      () => false,
      () => true
    );
    await b.client.waitUntil(() => notes(b).length >= 20, {
      timeout: 60_000,
      interval: 20
    });
    b.offline();
    const here = notes(b).length;
    if (!(await cut) || here >= COUNT)
      throw new Error(`the sync was not cut off: ${here} notes`);

    const swept = await sweep(b);
    if (swept !== 0)
      problems.push(`b purged ${swept} with ${here} of ${COUNT} notes here`);

    await steps([b, a, b]);
    await sweep(b);
    await steps([b, a, b]);
    return { notes: [], folders: [] };
  }
);
