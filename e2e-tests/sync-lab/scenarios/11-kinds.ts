// Every kind of note, with images, moved to two places by two devices of one
// account. Each device edits after its move. F, G, H are shared with m.
//   KM Markdown with images: a1 → G, later a2 → H.      Expect H.
//   KK Kanban:               a1 → vault, later a2 → G.  Expect G.
//   KD drawing with images:  a2 → vault, later a1 → H.  Expect H.
//   KP PDF with comments:    a1 → H, later a2 → G.      Expect G.
//   KT Typst:                a1 → G, later a2 → vault.  Expect vault, plus
//     one conflict copy: a plugin document both sides edited (documented).
// a2 syncs first, so the copy keeps a1's edit.
import {
  TYPST,
  accept,
  addCard,
  annotate,
  append,
  appendImage,
  createFolder,
  createNote,
  drawImage,
  importPdf,
  moveNote,
  share,
  typstAppend
} from '../helpers/data.js';
import type { Device } from '../lab.js';
import { scenario } from '../helpers/scenario.js';
import { later, step, steps } from '../helpers/sync.js';

await scenario(
  { devices: { a1: 'owner', a2: 'owner', m: 'member' }, fresh: 'owner' },
  async ({ d: { a1, a2, m }, accounts }) => {
    const f = await createFolder(a1, 'SL F');
    const g = await createFolder(a1, 'SL G');
    const h = await createFolder(a1, 'SL H');
    const ids = {
      KM: await createNote(a1, 'SL KM', f),
      KK: await createNote(a1, 'SL KK', f, 'kanban'),
      KD: await createNote(a1, 'SL KD', f, 'freeform'),
      KP: await importPdf(a1, 'SL KP', f),
      KT: await createNote(a1, 'SL KT', f, TYPST, '= Title\nSEED-KT\n')
    };
    await append(a1, ids.KM, 'SEED-KM');
    const images = [await appendImage(a1, ids.KM, '#284972', 'IMG-SEED-KM')];
    await addCard(a1, ids.KK, 'SEED-KK');
    const drawn = [await drawImage(a1, ids.KD, 'SEED-KD', '#6a4b17')];
    await annotate(a1, ids.KP, 'SEED-KP');
    await step(a1);
    for (const folder of [f, g, h])
      await share(a1, folder, accounts.member.username);
    await step(a1);
    await accept(m);
    await steps([m, a1, a2, m]);

    const colors: Record<string, string> = { a1: '#d9711e', a2: '#258d53' };
    const edit = async (d: Device, key: keyof typeof ids) => {
      const mark = `${d.name.toUpperCase()}-${key}`;
      if (key === 'KM')
        images.push(await appendImage(d, ids.KM, colors[d.name], mark));
      if (key === 'KK') await addCard(d, ids.KK, mark);
      if (key === 'KD')
        drawn.push(await drawImage(d, ids.KD, mark, colors[d.name]));
      if (key === 'KP') await annotate(d, ids.KP, mark);
      if (key === 'KT') await typstAppend(d, ids.KT, mark);
    };
    const move = async (
      d: Device,
      key: keyof typeof ids,
      target: string | null
    ) => {
      await moveNote(d, ids[key], target);
      await edit(d, key);
    };
    await move(a2, 'KD', null);
    await later();
    await move(a1, 'KM', g);
    await move(a1, 'KK', null);
    await move(a1, 'KD', h);
    await move(a1, 'KP', h);
    await move(a1, 'KT', g);
    await later();
    await move(a2, 'KM', h);
    await move(a2, 'KK', g);
    await move(a2, 'KP', g);
    await move(a2, 'KT', null);

    await steps([a2, a1, m], 6);
    const marks = (k: string) => [`SEED-${k}`, `A1-${k}`, `A2-${k}`];
    const owners = ['a1', 'a2'];
    return {
      notes: [
        {
          title: 'SL KM',
          id: ids.KM,
          at: 'S:/SL H',
          marks: marks('KM'),
          images,
          imageCount: 3
        },
        { title: 'SL KK', id: ids.KK, at: 'S:/SL G', marks: marks('KK') },
        {
          title: 'SL KD',
          id: ids.KD,
          at: 'S:/SL H',
          marks: marks('KD'),
          images: drawn,
          imageCount: 3
        },
        { title: 'SL KP', id: ids.KP, at: 'S:/SL G', marks: marks('KP') },
        {
          title: 'SL KT',
          id: ids.KT,
          at: '/',
          seen: owners,
          marks: ['SEED-KT', 'A2-KT']
        },
        {
          title: 'SL KT',
          copy: true,
          at: '/',
          seen: owners,
          marks: ['SEED-KT', 'A1-KT']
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
