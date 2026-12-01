// A vault folder X{N1, N2, Y{N3}} moved to two shared folders while offline.
// a1 moves X into F and adds N4 to it; later a2 moves X into G. The later
// move wins: X, Y and all four notes end in G, once, with both sides' edits.
import {
  accept,
  append,
  createFolder,
  createNote,
  moveFolder,
  seededNotes,
  share
} from '../helpers/data.js';
import { scenario } from '../helpers/scenario.js';
import { later, step, steps } from '../helpers/sync.js';

await scenario(
  { devices: { a1: 'owner', a2: 'owner', m: 'member' }, fresh: 'owner' },
  async ({ d: { a1, a2, m }, accounts }) => {
    const f = await createFolder(a1, 'SL F');
    const g = await createFolder(a1, 'SL G');
    const x = await createFolder(a1, 'SL X');
    const y = await createFolder(a1, 'SL Y', x);
    const ids = {
      ...(await seededNotes(a1, x, ['N1', 'N2'])),
      ...(await seededNotes(a1, y, ['N3']))
    };
    await step(a1);
    for (const folder of [f, g])
      await share(a1, folder, accounts.member.username);
    await step(a1);
    await accept(m);
    await steps([m, a1, a2, m]);

    await moveFolder(a1, x, f);
    await append(a1, ids.N1, 'A1-N1');
    const n4 = await createNote(a1, 'SL N4', x);
    await append(a1, n4, 'SEED-N4');
    await later();
    await moveFolder(a2, x, g);
    await append(a2, ids.N1, 'A2-N1');
    await append(a2, ids.N3, 'A2-N3');

    await steps([a1, a2, m], 6);
    return {
      notes: [
        {
          title: 'SL N1',
          id: ids.N1,
          at: 'S:/SL G/SL X',
          marks: ['SEED-N1', 'A1-N1', 'A2-N1']
        },
        { title: 'SL N2', id: ids.N2, at: 'S:/SL G/SL X', marks: ['SEED-N2'] },
        {
          title: 'SL N3',
          id: ids.N3,
          at: 'S:/SL G/SL X/SL Y',
          marks: ['SEED-N3', 'A2-N3']
        },
        { title: 'SL N4', id: n4, at: 'S:/SL G/SL X', marks: ['SEED-N4'] }
      ],
      folders: [
        { name: 'SL F', at: 'S:/SL F' },
        { name: 'SL G', at: 'S:/SL G' },
        { name: 'SL X', at: 'S:/SL G/SL X' },
        { name: 'SL Y', at: 'S:/SL G/SL X/SL Y' }
      ]
    };
  }
);
