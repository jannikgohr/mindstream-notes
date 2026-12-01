// A note's own move against a folder move that carries it. The note's own
// move wins whichever came later; a folder moved by a device that knew of
// the note's move takes it along. F, G, H are shared with m.
//   NB in vault X: a1 carries X → F, later a2 moves NB → G.       Expect G.
//   P in vault W:  a2 moves P → G, later a1 carries W → F.        Expect G.
//   IND in F/X2/Y2: a1 moves X2 → G and IND → vault, later a2
//                   moves X2 → H.                                 Expect vault.
//   K: a1 moves K from G into vault XV and both devices sync;
//      later a2 moves XV → H.                                     Expect H/XV.
//   NC in X/Y: a1 carries X → F, later a2 moves NC to the vault root. A
//              move inside the vault is a move of the note too. Expect vault.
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
import { later, step, steps } from '../helpers/sync.js';

await scenario(
  { devices: { a1: 'owner', a2: 'owner', m: 'member' }, fresh: 'owner' },
  async ({ d: { a1, a2, m }, accounts }) => {
    const f = await createFolder(a1, 'SL F');
    const g = await createFolder(a1, 'SL G');
    const h = await createFolder(a1, 'SL H');
    const x = await createFolder(a1, 'SL X');
    const y = await createFolder(a1, 'SL Y', x);
    const w = await createFolder(a1, 'SL W');
    const xv = await createFolder(a1, 'SL XV');
    const x2 = await createFolder(a1, 'SL X2', f);
    const y2 = await createFolder(a1, 'SL Y2', x2);
    const ids = {
      ...(await seededNotes(a1, x, ['NA', 'NB'])),
      ...(await seededNotes(a1, y, ['NC'])),
      ...(await seededNotes(a1, w, ['P'])),
      ...(await seededNotes(a1, y2, ['IND'])),
      ...(await seededNotes(a1, g, ['K']))
    };
    const seedImage = await appendImage(a1, ids.NA, '#284972', 'IMG-SEED');
    await step(a1);
    for (const folder of [f, g, h])
      await share(a1, folder, accounts.member.username);
    await step(a1);
    await accept(m);
    await steps([m, a1, a2, m]);
    await moveNote(a1, ids.K, xv);
    await append(a1, ids.K, 'A1-K');
    await steps([a1, a2]);

    await moveNote(a2, ids.P, g);
    await append(a2, ids.P, 'A2-P');
    await later();
    await moveFolder(a1, x, f);
    for (const k of ['NA', 'NB', 'NC'] as const)
      await append(a1, ids[k], `A1-${k}`);
    await moveFolder(a1, w, f);
    await append(a1, ids.P, 'A1-P');
    await moveFolder(a1, x2, g);
    await moveNote(a1, ids.IND, null);
    await append(a1, ids.IND, 'A1-IND');
    await later();
    await moveNote(a2, ids.NB, g);
    await append(a2, ids.NB, 'A2-NB');
    const image = await appendImage(a2, ids.NA, '#258d53', 'A2-NA');
    await moveNote(a2, ids.NC, null);
    await append(a2, ids.NC, 'A2-NC');
    await moveFolder(a2, x2, h);
    await append(a2, ids.IND, 'A2-IND');
    await moveFolder(a2, xv, h);
    await append(a2, ids.K, 'A2-K');

    await steps([a1, a2, m], 7);
    const marks = (k: string) => [`SEED-${k}`, `A1-${k}`, `A2-${k}`];
    return {
      notes: [
        {
          title: 'SL NA',
          id: ids.NA,
          at: 'S:/SL F/SL X',
          marks: marks('NA'),
          images: [seedImage, image],
          imageCount: 2
        },
        { title: 'SL NB', id: ids.NB, at: 'S:/SL G', marks: marks('NB') },
        {
          title: 'SL NC',
          id: ids.NC,
          at: '/',
          seen: ['a1', 'a2'],
          marks: marks('NC')
        },
        { title: 'SL P', id: ids.P, at: 'S:/SL G', marks: marks('P') },
        {
          title: 'SL IND',
          id: ids.IND,
          at: '/',
          seen: ['a1', 'a2'],
          marks: marks('IND')
        },
        { title: 'SL K', id: ids.K, at: 'S:/SL H/SL XV', marks: marks('K') }
      ],
      folders: [
        { name: 'SL F', at: 'S:/SL F' },
        { name: 'SL G', at: 'S:/SL G' },
        { name: 'SL H', at: 'S:/SL H' },
        { name: 'SL X', at: 'S:/SL F/SL X' },
        { name: 'SL Y', at: 'S:/SL F/SL X/SL Y' },
        { name: 'SL W', at: 'S:/SL F/SL W' },
        { name: 'SL X2', at: 'S:/SL H/SL X2' },
        { name: 'SL Y2', at: 'S:/SL H/SL X2/SL Y2' },
        { name: 'SL XV', at: 'S:/SL H/SL XV' }
      ]
    };
  }
);
