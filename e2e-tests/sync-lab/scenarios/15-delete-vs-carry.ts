// a1 trashes and deletes notes while a2, not knowing, moves the vault
// folder they are in into F, which is shared with m. The delete wins: a2's
// folder move does not bring them back. Folder P syncs a1 first, R a2 first.
//   gone: deleted for good. Stays deleted, on m too.
//   bin: trashed. Stays in the trash and in the vault, at its top.
//   kept: deleted for good, and a2 edits it afterwards. The edit wins, and
//     it goes with the folder.
//   stay: untouched, goes with the folder.
//   Q, an empty subfolder deleted for good: stays deleted.
//   T, a subfolder with the note deep, trashed: both stay in the trash and
//   in the vault, T at its top.
//   K, in P only, a subfolder deleted for good with the note held in it,
//     which a2 edits afterwards: both go with the folder, and no queued
//     delete of K is left behind. In R's order K is lost today and the note
//     lands at the top of F: a1 retires K's copy before the note arrives.
import {
  accept,
  append,
  createFolder,
  moveFolder,
  purge,
  seededNotes,
  share,
  trash
} from '../helpers/data.js';
import { scenario } from '../helpers/scenario.js';
import { later, step, steps } from '../helpers/sync.js';

await scenario(
  { devices: { a1: 'owner', a2: 'owner', m: 'member' }, fresh: 'owner' },
  async ({ d: { a1, a2, m }, devices, accounts, problems }) => {
    const f = await createFolder(a1, 'SL F');
    const sets = [
      { key: 'P', order: [a1, a2] },
      { key: 'R', order: [a2, a1] }
    ];
    const folder: Record<string, string> = {};
    const empty: Record<string, string> = {};
    const binned: Record<string, string> = {};
    const ids: Record<string, string> = {};
    for (const { key } of sets) {
      folder[key] = await createFolder(a1, `SL ${key}`);
      empty[key] = await createFolder(a1, `SL ${key}Q`, folder[key]);
      binned[key] = await createFolder(a1, `SL ${key}T`, folder[key]);
      Object.assign(ids, await seededNotes(a1, binned[key], [`${key}deep`]));
      Object.assign(
        ids,
        await seededNotes(
          a1,
          folder[key],
          ['gone', 'bin', 'kept', 'stay'].map((n) => `${key}${n}`)
        )
      );
    }
    const held = await createFolder(a1, 'SL PK', folder.P);
    Object.assign(ids, await seededNotes(a1, held, ['Pheld']));
    await step(a1);
    await share(a1, f, accounts.member.username);
    await step(a1);
    await accept(m);
    await steps([m, a1, a2, m]);

    for (const { key, order } of sets) {
      await trash(a1, ids[`${key}gone`]);
      await purge(a1, ids[`${key}gone`]);
      await trash(a1, ids[`${key}bin`]);
      await trash(a1, ids[`${key}kept`]);
      await purge(a1, ids[`${key}kept`]);
      await purge(a1, empty[key], 'folder');
      await trash(a1, binned[key], 'folder');
      if (key === 'P') await purge(a1, held, 'folder');
      await later();
      await moveFolder(a2, folder[key], f);
      await append(a2, ids[`${key}kept`], `A2-${key}kept`);
      if (key === 'P') await append(a2, ids.Pheld, 'A2-Pheld');
      await steps(order);
      await steps([a1, a2, m], 3);
    }
    for (const d of devices) {
      for (const { key } of sets) {
        const left = d.query(
          'SELECT id FROM notes WHERE id = ? UNION ALL SELECT id FROM collections WHERE id = ?',
          ids[`${key}gone`],
          empty[key]
        );
        if (left.length)
          problems.push(`${d.name}: ${key} still has a deleted row`);
      }
      const queued = d.query(
        "SELECT uid FROM sync_items WHERE kind = 'folder' AND state = 'retiring'"
      );
      if (queued.length)
        problems.push(
          `${d.name}: ${queued.length} folder deletes still queued`
        );
    }

    const owners = ['a1', 'a2'];
    return {
      notes: sets.flatMap(({ key }) => [
        {
          title: `SL ${key}bin`,
          id: ids[`${key}bin`],
          at: '/ [trashed]',
          seen: owners,
          marks: [`SEED-${key}bin`]
        },
        {
          title: `SL ${key}deep`,
          id: ids[`${key}deep`],
          at: `/SL ${key}T [trashed]`,
          seen: owners,
          marks: [`SEED-${key}deep`]
        },
        {
          title: `SL ${key}kept`,
          id: ids[`${key}kept`],
          at: `S:/SL F/SL ${key}`,
          marks: [`SEED-${key}kept`, `A2-${key}kept`]
        },
        ...(key === 'P'
          ? [
              {
                title: 'SL Pheld',
                id: ids.Pheld,
                at: 'S:/SL F/SL P/SL PK',
                marks: ['SEED-Pheld', 'A2-Pheld']
              }
            ]
          : []),
        {
          title: `SL ${key}stay`,
          id: ids[`${key}stay`],
          at: `S:/SL F/SL ${key}`,
          marks: [`SEED-${key}stay`]
        }
      ]),
      folders: [
        { name: 'SL F', at: 'S:/SL F' },
        { name: 'SL PK', at: 'S:/SL F/SL P/SL PK' },
        ...sets.flatMap(({ key }) => [
          { name: `SL ${key}`, at: `S:/SL F/SL ${key}` },
          { name: `SL ${key}T`, at: `/SL ${key}T [trashed]`, seen: owners }
        ])
      ]
    };
  }
);
