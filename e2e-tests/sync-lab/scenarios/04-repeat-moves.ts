// Several moves of one note on one device against a single later move on
// another. Moves are ordered by time alone, so the later single move wins.
// F, G, H are shared with an account that has no device here.
//   round: a1 F → vault → F, later a2 → G.   Expect G.
//   twice: a1 F → G → vault, later a2 → H.   Expect H.
//   once:  a1 F → G, later a2 → H.           Expect H.
//   typst: a1 F → G, later a2 → H.           Expect H.
// a2 syncs first, then a1 restarts, then both sync in turn.
import {
  TYPST,
  append,
  createFolder,
  createNote,
  moveNote,
  seededNotes,
  share,
  typstAppend
} from '../helpers/data.js';
import { scenario } from '../helpers/scenario.js';
import { later, step, steps } from '../helpers/sync.js';

await scenario(
  {
    devices: { a1: 'owner', a2: 'owner' },
    accounts: ['member'],
    fresh: 'owner'
  },
  async ({ d: { a1, a2 }, accounts }) => {
    const f = await createFolder(a1, 'SL F');
    const g = await createFolder(a1, 'SL G');
    const h = await createFolder(a1, 'SL H');
    const ids = await seededNotes(a1, f, ['round', 'twice', 'once']);
    const typst = await createNote(a1, 'SL typst', f, TYPST, '= SEED-typst\n');
    await step(a1);
    for (const folder of [f, g, h])
      await share(a1, folder, accounts.member.username);
    await steps([a1, a2], 2);

    await moveNote(a1, ids.round, null);
    await moveNote(a1, ids.round, f);
    await moveNote(a1, ids.twice, g);
    await moveNote(a1, ids.twice, null);
    await moveNote(a1, ids.once, g);
    await moveNote(a1, typst, g);
    await typstAppend(a1, typst, 'A1-typst');
    for (const [k, id] of Object.entries(ids)) await append(a1, id, `A1-${k}`);
    await later();
    await moveNote(a2, ids.round, g);
    await moveNote(a2, ids.twice, h);
    await moveNote(a2, ids.once, h);
    await moveNote(a2, typst, h);
    for (const [k, id] of Object.entries(ids)) await append(a2, id, `A2-${k}`);

    await steps([a2], 2);
    await a1.restart();
    await steps([a2, a1], 6);
    const marks = (k: string) => [`SEED-${k}`, `A1-${k}`, `A2-${k}`];
    return {
      notes: [
        {
          title: 'SL round',
          id: ids.round,
          at: 'S:/SL G',
          marks: marks('round')
        },
        {
          title: 'SL twice',
          id: ids.twice,
          at: 'S:/SL H',
          marks: marks('twice')
        },
        { title: 'SL once', id: ids.once, at: 'S:/SL H', marks: marks('once') },
        {
          title: 'SL typst',
          id: typst,
          at: 'S:/SL H',
          marks: ['SEED-typst', 'A1-typst']
        }
      ],
      folders: [
        { name: 'SL F', at: 'S:/SL F' },
        { name: 'SL G', at: 'S:/SL G' },
        { name: 'SL H', at: 'S:/SL H' }
      ]
    };
  }
);
