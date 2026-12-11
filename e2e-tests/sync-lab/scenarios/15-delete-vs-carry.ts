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
//   K, a subfolder deleted for good with the note held in it, which a2
//     edits afterwards: a deleted folder stays deleted, in both orders. The
//     note goes to the top of the space it is in, the top of F, and no
//     queued delete of K is left behind.
//   D, a vault folder a2 does not move, deleted for good while a2 edits a
//     note in it and makes a new one there: D stays deleted, both notes go
//     to the top of the vault.
import {
  accept,
  append,
  createFolder,
  createNote,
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
    const held: Record<string, string> = {};
    const dropped: Record<string, string> = {};
    for (const { key } of sets) {
      held[key] = await createFolder(a1, `SL ${key}K`, folder[key]);
      Object.assign(ids, await seededNotes(a1, held[key], [`${key}held`]));
      dropped[key] = await createFolder(a1, `SL ${key}D`, null);
      Object.assign(ids, await seededNotes(a1, dropped[key], [`${key}dedit`]));
    }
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
      await purge(a1, held[key], 'folder');
      await purge(a1, dropped[key], 'folder');
      await later();
      await moveFolder(a2, folder[key], f);
      await append(a2, ids[`${key}kept`], `A2-${key}kept`);
      await append(a2, ids[`${key}held`], `A2-${key}held`);
      await append(a2, ids[`${key}dedit`], `A2-${key}dedit`);
      ids[`${key}dnew`] = await createNote(a2, `SL ${key}dnew`, dropped[key]);
      await steps(order);
      await steps([a1, a2, m], 3);
    }
    for (const d of devices) {
      for (const { key } of sets) {
        const left = d.query(
          'SELECT id FROM notes WHERE id = ? UNION ALL SELECT id FROM collections WHERE id IN (?, ?, ?)',
          ids[`${key}gone`],
          empty[key],
          held[key],
          dropped[key]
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
        {
          title: `SL ${key}held`,
          id: ids[`${key}held`],
          at: 'S:/SL F',
          marks: [`SEED-${key}held`, `A2-${key}held`]
        },
        {
          title: `SL ${key}dedit`,
          id: ids[`${key}dedit`],
          at: '/',
          seen: owners,
          marks: [`SEED-${key}dedit`, `A2-${key}dedit`]
        },
        {
          title: `SL ${key}dnew`,
          id: ids[`${key}dnew`],
          at: '/',
          seen: owners
        },
        {
          title: `SL ${key}stay`,
          id: ids[`${key}stay`],
          at: `S:/SL F/SL ${key}`,
          marks: [`SEED-${key}stay`]
        }
      ]),
      folders: [
        { name: 'SL F', at: 'S:/SL F' },
        ...sets.flatMap(({ key }) => [
          { name: `SL ${key}`, at: `S:/SL F/SL ${key}` },
          { name: `SL ${key}T`, at: `/SL ${key}T [trashed]`, seen: owners }
        ])
      ]
    };
  }
);
