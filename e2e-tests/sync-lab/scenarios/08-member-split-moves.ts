// A member's offline edit while the owner's two devices move the note to two
// places. m can write to F and G and only read R; H is a vault folder. m
// syncs only after the owner's devices have settled.
//   Q4: a1 → G, later a2 → R.     Expect R; m's edit as a conflict copy in F.
//   Q5: a1 → G, later a2 → H.     Expect vault H; m's edit as a conflict copy in F.
//   Q6: a1 → vault, later a2 → G. Expect G with m's edit merged.
import {
  accept,
  append,
  createFolder,
  moveNote,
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
    const r = await createFolder(a1, 'SL R');
    const h = await createFolder(a1, 'SL H');
    const ids = await seededNotes(a1, f, ['Q4', 'Q5', 'Q6']);
    await step(a1);
    for (const folder of [f, g])
      await share(a1, folder, accounts.member.username);
    await share(a1, r, accounts.member.username, 'read_only');
    await step(a1);
    await accept(m);
    await steps([m, a1, a2, m]);

    for (const [key, id] of Object.entries(ids))
      await append(m, id, `M-${key}`);
    await moveNote(a1, ids.Q4, g);
    await moveNote(a1, ids.Q5, g);
    await moveNote(a1, ids.Q6, null);
    for (const [key, id] of Object.entries(ids))
      await append(a1, id, `A1-${key}`);
    await later();
    await moveNote(a2, ids.Q4, r);
    await moveNote(a2, ids.Q5, h);
    await moveNote(a2, ids.Q6, g);
    for (const [key, id] of Object.entries(ids))
      await append(a2, id, `A2-${key}`);

    await steps([a1, a2], 4);
    await steps([m], 3);
    await steps([a1, a2, m], 4);
    const owner = (k: string) => [`SEED-${k}`, `A1-${k}`, `A2-${k}`];
    return {
      notes: [
        {
          title: 'SL Q4',
          id: ids.Q4,
          at: 'S:/SL R',
          marks: owner('Q4'),
          absent: ['M-Q4']
        },
        {
          title: 'SL Q4',
          copy: true,
          notId: ids.Q4,
          at: 'S:/SL F',
          marks: ['M-Q4']
        },
        {
          title: 'SL Q5',
          id: ids.Q5,
          at: '/SL H',
          seen: ['a1', 'a2'],
          marks: owner('Q5'),
          absent: ['M-Q5']
        },
        {
          title: 'SL Q5',
          copy: true,
          notId: ids.Q5,
          at: 'S:/SL F',
          marks: ['M-Q5']
        },
        {
          title: 'SL Q6',
          id: ids.Q6,
          at: 'S:/SL G',
          marks: [...owner('Q6'), 'M-Q6']
        }
      ],
      folders: [
        { name: 'SL F', at: 'S:/SL F' },
        { name: 'SL G', at: 'S:/SL G' },
        { name: 'SL R', at: 'S:/SL R' },
        { name: 'SL H', at: '/SL H', seen: ['a1', 'a2'] }
      ]
    };
  }
);
