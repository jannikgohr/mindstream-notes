// The device whose moves win is cut off in the middle of syncs and restarted
// between them. F, G, H are shared with m.
//   a1 moves N1 → G and vault folder X{XN, XI (image)} → F; later a2 moves
//   N1 → H and X → G and adds an image to XI. a1 syncs. a2's syncs are cut
//   at 250 and 900 ms, a2 restarts, its next sync is cut at 1800 ms; m's at
//   600 ms; a1's at 500 ms and a1 restarts.
// Expect N1 in H and X in G, with both sides' edits and all images.
import {
  accept,
  append,
  appendImage,
  createFolder,
  moveFolder,
  moveNote,
  seededNotes,
  share
} from '../helpers/data.js';
import { scenario } from '../helpers/scenario.js';
import { cutSync, later, step, steps } from '../helpers/sync.js';

await scenario(
  { devices: { a1: 'owner', a2: 'owner', m: 'member' } },
  async ({ d: { a1, a2, m }, accounts }) => {
    const f = await createFolder(a1, 'SL F');
    const g = await createFolder(a1, 'SL G');
    const h = await createFolder(a1, 'SL H');
    const x = await createFolder(a1, 'SL X');
    const ids = {
      ...(await seededNotes(a1, f, ['N1'])),
      ...(await seededNotes(a1, x, ['XN', 'XI']))
    };
    const images = [await appendImage(a1, ids.XI, '#284972', 'IMG-A1-XI')];
    await step(a1);
    for (const folder of [f, g, h])
      await share(a1, folder, accounts.member.username);
    await step(a1);
    await accept(m);
    await steps([m, a1, a2, m]);

    await moveNote(a1, ids.N1, g);
    await append(a1, ids.N1, 'A1-N1');
    await moveFolder(a1, x, f);
    await append(a1, ids.XN, 'A1-XN');
    await append(a1, ids.XI, 'A1-XI');
    await later();
    await moveNote(a2, ids.N1, h);
    await append(a2, ids.N1, 'A2-N1');
    await moveFolder(a2, x, g);
    await append(a2, ids.XN, 'A2-XN');
    images.push(await appendImage(a2, ids.XI, '#258d53', 'IMG-A2-XI'));

    await step(a1);
    await cutSync(a2, 250);
    await cutSync(a2, 900);
    await a2.restart();
    await cutSync(a2, 1800);
    await cutSync(m, 600);
    await cutSync(a1, 500);
    await a1.restart();
    await steps([a1, a2, m], 6);
    return {
      notes: [
        {
          title: 'SL N1',
          id: ids.N1,
          at: 'S:/SL H',
          marks: ['SEED-N1', 'A1-N1', 'A2-N1']
        },
        {
          title: 'SL XN',
          id: ids.XN,
          at: 'S:/SL G/SL X',
          marks: ['SEED-XN', 'A1-XN', 'A2-XN']
        },
        {
          title: 'SL XI',
          id: ids.XI,
          at: 'S:/SL G/SL X',
          marks: ['SEED-XI', 'IMG-A1-XI', 'A1-XI', 'IMG-A2-XI'],
          images,
          imageCount: 2
        }
      ],
      folders: [
        { name: 'SL F', at: 'S:/SL F' },
        { name: 'SL G', at: 'S:/SL G' },
        { name: 'SL H', at: 'S:/SL H' },
        { name: 'SL X', at: 'S:/SL G/SL X' }
      ]
    };
  }
);
