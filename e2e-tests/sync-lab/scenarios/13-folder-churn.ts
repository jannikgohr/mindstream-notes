// A vault folder X{X1 (image), X2, X3, Y{Y1}} moved to two places, with
// changes on the device whose move loses. m is in F and H; G is shared with
// another account, so m never sees it.
//   a1 moves X → F, edits X1, adds X4, deletes X2 for good, trashes X3,
//   moves Y1 → H, and syncs; m syncs.
//   Later a2, which saw none of it, moves X → G, edits X1, adds X5 with an
//   image.
// Expect X and everything in it in G. Y1 stays in H: its own move wins over
// the carry. X2 comes back in G: a deleted note returns when another device
// moved its folder without seeing the delete (documented). X3 stays in the
// trash: trashing it out of the shared folder moved it to the vault.
import {
  accept,
  append,
  appendImage,
  createFolder,
  createNote,
  moveFolder,
  moveNote,
  purge,
  seededNotes,
  share,
  trash
} from '../helpers/data.js';
import { scenario } from '../helpers/scenario.js';
import { later, step, steps } from '../helpers/sync.js';

await scenario(
  {
    devices: { a1: 'owner', a2: 'owner', m: 'member' },
    accounts: ['other'],
    fresh: 'owner'
  },
  async ({ d: { a1, a2, m }, accounts }) => {
    const f = await createFolder(a1, 'SL F');
    const g = await createFolder(a1, 'SL G');
    const h = await createFolder(a1, 'SL H');
    const x = await createFolder(a1, 'SL X');
    const y = await createFolder(a1, 'SL Y', x);
    const ids = {
      ...(await seededNotes(a1, x, ['X1', 'X2', 'X3'])),
      ...(await seededNotes(a1, y, ['Y1']))
    };
    const images = [await appendImage(a1, ids.X1, '#284972', 'IMG-A1-X1')];
    await step(a1);
    await share(a1, g, accounts.other.username);
    for (const folder of [f, h])
      await share(a1, folder, accounts.member.username);
    await step(a1);
    await accept(m);
    await steps([m, a1, a2, m]);

    await moveFolder(a1, x, f);
    await append(a1, ids.X1, 'A1-X1');
    const x4 = await createNote(a1, 'SL X4', x);
    await append(a1, x4, 'SEED-X4');
    await purge(a1, ids.X2);
    await trash(a1, ids.X3);
    await moveNote(a1, ids.Y1, h);
    await append(a1, ids.Y1, 'A1-Y1');
    await step(a1);
    await step(m);
    await later();
    await moveFolder(a2, x, g);
    await append(a2, ids.X1, 'A2-X1');
    const x5 = await createNote(a2, 'SL X5', x);
    await append(a2, x5, 'SEED-X5');
    const x5Image = await appendImage(a2, x5, '#258d53', 'IMG-A2-X5');

    await steps([a2, m, a1], 6);
    const owners = ['a1', 'a2'];
    const inX = 'S:/SL G/SL X';
    return {
      notes: [
        {
          title: 'SL X1',
          id: ids.X1,
          at: inX,
          seen: owners,
          marks: ['SEED-X1', 'IMG-A1-X1', 'A1-X1', 'A2-X1'],
          images
        },
        {
          title: 'SL X2',
          id: ids.X2,
          at: inX,
          seen: owners,
          marks: ['SEED-X2']
        },
        {
          title: 'SL X3',
          id: ids.X3,
          at: '/Trash [trashed]',
          seen: owners,
          marks: ['SEED-X3']
        },
        { title: 'SL X4', id: x4, at: inX, seen: owners, marks: ['SEED-X4'] },
        {
          title: 'SL X5',
          id: x5,
          at: inX,
          seen: owners,
          marks: ['SEED-X5'],
          images: [x5Image]
        },
        {
          title: 'SL Y1',
          id: ids.Y1,
          at: 'S:/SL H',
          marks: ['SEED-Y1', 'A1-Y1']
        }
      ],
      folders: [
        { name: 'SL F', at: 'S:/SL F' },
        { name: 'SL G', at: 'S:/SL G', seen: owners },
        { name: 'SL H', at: 'S:/SL H' },
        { name: 'SL X', at: inX, seen: owners },
        { name: 'SL Y', at: `${inX}/SL Y`, seen: owners }
      ]
    };
  }
);
