// Sharing and unsharing a folder on one device while the other, offline,
// moves notes out of it. Sharing carries what is in a folder; a note's own
// move wins over that carry. G and U are shared with m; K is a vault folder.
//   a1 shares K with m and stops sharing U, and syncs.
//   Later a2, which saw neither, moves K2 and U2 into G.
// Expect K shared holding K1, U back in the vault holding U1 (gone for m),
// K2 and U2 in G. a2 restarts halfway through the rounds.
import {
  accept,
  append,
  createFolder,
  moveNote,
  seededNotes,
  share,
  stopSharing
} from '../helpers/data.js';
import { scenario } from '../helpers/scenario.js';
import { later, step, steps } from '../helpers/sync.js';

await scenario(
  { devices: { a1: 'owner', a2: 'owner', m: 'member' }, fresh: 'owner' },
  async ({ d: { a1, a2, m }, accounts }) => {
    const g = await createFolder(a1, 'SL G');
    const u = await createFolder(a1, 'SL U');
    const k = await createFolder(a1, 'SL K');
    const ids = {
      ...(await seededNotes(a1, u, ['U1', 'U2'])),
      ...(await seededNotes(a1, k, ['K1', 'K2']))
    };
    await step(a1);
    for (const folder of [g, u])
      await share(a1, folder, accounts.member.username);
    await step(a1);
    await accept(m);
    await steps([m, a1, a2, m]);

    await share(a1, k, accounts.member.username);
    await stopSharing(a1, u);
    await step(a1);
    for (const key of ['K1', 'K2', 'U1', 'U2'] as const)
      await append(a1, ids[key], `A1-${key}`);
    await later();
    await moveNote(a2, ids.K2, g);
    await append(a2, ids.K2, 'A2-K2');
    await moveNote(a2, ids.U2, g);
    await append(a2, ids.U2, 'A2-U2');
    await accept(m);

    await steps([a1, a2, m], 6);
    await a2.restart();
    await steps([a1, a2, m], 3);
    const owners = ['a1', 'a2'];
    return {
      notes: [
        {
          title: 'SL K1',
          id: ids.K1,
          at: 'S:/SL K',
          marks: ['SEED-K1', 'A1-K1']
        },
        {
          title: 'SL K2',
          id: ids.K2,
          at: 'S:/SL G',
          marks: ['SEED-K2', 'A1-K2', 'A2-K2']
        },
        {
          title: 'SL U1',
          id: ids.U1,
          at: '/SL U',
          seen: owners,
          marks: ['SEED-U1', 'A1-U1']
        },
        {
          title: 'SL U2',
          id: ids.U2,
          at: 'S:/SL G',
          marks: ['SEED-U2', 'A1-U2', 'A2-U2']
        }
      ],
      folders: [
        { name: 'SL G', at: 'S:/SL G' },
        { name: 'SL K', at: 'S:/SL K' },
        { name: 'SL U', at: '/SL U', seen: owners }
      ]
    };
  }
);
