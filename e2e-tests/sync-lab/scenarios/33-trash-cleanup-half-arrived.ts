// The clean-up of the trash runs on a device that has only a part of what is
// in an old folder. The account keeps its trash for 30 days. a trashed the
// folder F with 120 notes 40 days ago. b has synced since it started, so its
// clean-up may delete, and its next sync fails once 20 of the notes are there.
//   Expect b's clean-up to purge nothing then, and F to go with all its notes
//   after a sync that runs through. No note may end at the top.
import { DatabaseSync } from 'node:sqlite';
import { findDb, type Device } from '../lab.js';
import { createFolder, createNote, trash } from '../helpers/data.js';
import { notes } from '../helpers/read.js';
import { scenario } from '../helpers/scenario.js';
import { step, steps } from '../helpers/sync.js';

const COUNT = 120;
/** Behind the app's back. */
const sql = (d: Device, statement: string) => {
  const db = new DatabaseSync(findDb(d.profileDir)!);
  db.exec('PRAGMA busy_timeout = 10000');
  db.exec(statement);
  db.close();
};
const sweep = (d: Device) =>
  d.invoke<number>('sweep_trash_retention', { days: 30 });

await scenario(
  { devices: { a: 'owner', b: 'owner' } },
  async ({ d: { a, b }, problems }) => {
    await steps([a, b]);
    const f = await createFolder(a, 'SL F');
    for (let i = 0; i < COUNT; i++) await createNote(a, `SL ${i}`, f);
    await trash(a, f, 'folder');
    const old = Date.now() - 40 * 86_400_000;
    sql(
      a,
      `UPDATE collections SET trashed_at = ${old}, modified = ${old}, moved_at = ${old},
                   rev = rev + 1
             WHERE id = '${f}'`
    );
    await step(a);

    sql(
      b,
      `CREATE TRIGGER half BEFORE INSERT ON notes
             WHEN (SELECT COUNT(*) FROM notes WHERE title LIKE 'SL %') = 20
             BEGIN SELECT RAISE(ABORT, 'simulated'); END`
    );
    b.online();
    const failed = await b.invoke('sync_now').then(
      () => false,
      () => true
    );
    b.offline();
    const here = notes(b).length;
    if (!failed || here !== 20)
      throw new Error(`the sync did not stop half way: ${here} notes`);

    const swept = await sweep(b);
    if (swept !== 0)
      problems.push(`b purged ${swept} with ${here} of ${COUNT} notes here`);
    sql(b, 'DROP TRIGGER half');

    await steps([b, a, b]);
    await sweep(b);
    await steps([b, a, b]);
    return { notes: [], folders: [] };
  }
);
