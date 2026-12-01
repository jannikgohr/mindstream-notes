// A device signs out and back in around a move that loses. F, G, H are
// shared with an account that has no device here.
//   before: a1 moves the note and vault folder X{XN} into G, later a2 moves
//     both into H; a1 signs out without having pushed.
//   after: the same with a second note, but a1 pushes its move first.
// a2 syncs while a1 is signed out. Both rows end in H with both edits.
import {
  append,
  createFolder,
  moveFolder,
  moveNote,
  seededNotes,
  share
} from '../helpers/data.js';
import { scenario } from '../helpers/scenario.js';
import { later, signIn, signOut, step, steps } from '../helpers/sync.js';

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
    const x = await createFolder(a1, 'SL X');
    for (const folder of [f, g, h])
      await share(a1, folder, accounts.member.username);
    const ids = {
      ...(await seededNotes(a1, f, ['before', 'after'])),
      ...(await seededNotes(a1, x, ['XN']))
    };
    await steps([a1, a2]);

    for (const key of ['before', 'after'] as const) {
      await moveNote(a1, ids[key], g);
      await append(a1, ids[key], `A1-${key}`);
      if (key === 'before') {
        await moveFolder(a1, x, g);
        await append(a1, ids.XN, 'A1-XN');
      }
      await later();
      await moveNote(a2, ids[key], h);
      await append(a2, ids[key], `A2-${key}`);
      if (key === 'before') {
        await moveFolder(a2, x, h);
        await append(a2, ids.XN, 'A2-XN');
      }
      if (key === 'after') await step(a1);
      await signOut(a1);
      await steps([a2], 2);
      await signIn(a1, accounts.owner);
      await steps([a1, a2], 5);
    }

    const marks = (k: string) => [`SEED-${k}`, `A1-${k}`, `A2-${k}`];
    return {
      notes: [
        {
          title: 'SL before',
          id: ids.before,
          at: 'S:/SL H',
          marks: marks('before')
        },
        {
          title: 'SL after',
          id: ids.after,
          at: 'S:/SL H',
          marks: marks('after')
        },
        { title: 'SL XN', id: ids.XN, at: 'S:/SL H/SL X', marks: marks('XN') }
      ],
      folders: [
        { name: 'SL F', at: 'S:/SL F' },
        { name: 'SL G', at: 'S:/SL G' },
        { name: 'SL H', at: 'S:/SL H' },
        { name: 'SL X', at: 'S:/SL H/SL X' }
      ]
    };
  }
);
