// Two devices of one account move a note to two places while offline. The
// later move wins everywhere, once, with both sides' edits.
//   R: a1 → vault, later a2 → G.   Expect G.
//   Q: a2 → G, later a1 → vault.   Expect vault (m loses it).
//   S: a1 → G, later a2 → H.       Expect H.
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
    const h = await createFolder(a1, 'SL H');
    const ids = await seededNotes(a1, f, ['R', 'Q', 'S']);
    await step(a1);
    for (const folder of [f, g, h])
      await share(a1, folder, accounts.member.username);
    await step(a1);
    await accept(m);
    await steps([m, a1, a2, m]);

    await moveNote(a1, ids.R, null);
    await append(a1, ids.R, 'A1-R');
    await moveNote(a2, ids.Q, g);
    await append(a2, ids.Q, 'A2-Q');
    await moveNote(a1, ids.S, g);
    await append(a1, ids.S, 'A1-S');
    await later();
    await moveNote(a2, ids.R, g);
    await append(a2, ids.R, 'A2-R');
    await moveNote(a1, ids.Q, null);
    await append(a1, ids.Q, 'A1-Q');
    await moveNote(a2, ids.S, h);
    await append(a2, ids.S, 'A2-S');

    await steps([a1, a2, m], 6);
    const marks = (k: string) => [`SEED-${k}`, `A1-${k}`, `A2-${k}`];
    return {
      notes: [
        { title: 'SL R', id: ids.R, at: 'S:/SL G', marks: marks('R') },
        {
          title: 'SL Q',
          id: ids.Q,
          at: '/',
          seen: ['a1', 'a2'],
          marks: marks('Q')
        },
        { title: 'SL S', id: ids.S, at: 'S:/SL H', marks: marks('S') }
      ],
      folders: [
        { name: 'SL F', at: 'S:/SL F' },
        { name: 'SL G', at: 'S:/SL G' },
        { name: 'SL H', at: 'S:/SL H' }
      ]
    };
  }
);
