// Folders in the trash on both devices, each with a note and a subfolder with
// another note. The first two notes show an image. While both are offline a restores some,
// and b deletes all of them for good.
//   early: b syncs first. Expect it back on b, whole.
//   late: a syncs first. Expect b to drop its delete, and nothing missing.
//   changed: a adds to its note and leaves it in the trash. Expect the folder
//     to stay deleted, and the note at the top. It is out of the trash, as
//     only the folder was in there.
//   left: nothing done to it. Expect it gone from both.
import {
  append,
  appendImage,
  createFolder,
  purge,
  seededNotes,
  trash
} from '../helpers/data.js';
import { folders } from '../helpers/read.js';
import { scenario } from '../helpers/scenario.js';
import { step, steps } from '../helpers/sync.js';
import type { Device } from '../lab.js';

async function tree(d: Device, name: string, color?: string) {
  const folder = await createFolder(d, `SL ${name}`);
  const inside = await createFolder(d, `SL ${name} sub`, folder);
  const note = (await seededNotes(d, folder, [`${name} note`]))[`${name} note`];
  const deep = (await seededNotes(d, inside, [`${name} deep`]))[`${name} deep`];
  const image = color
    ? await appendImage(d, note, color, `IMG-${name}`)
    : undefined;
  await trash(d, folder, 'folder');
  return { folder, note, deep, image };
}

const restore = (d: Device, id: string) =>
  d.invoke('restore_many', { items: [{ kind: 'folder', id }] });

await scenario(
  { devices: { a: 'owner', b: 'owner' } },
  async ({ d: { a, b }, problems }) => {
    const early = await tree(a, 'early', '#2a5f43');
    const late = await tree(a, 'late', '#5f2a43');
    const changed = await tree(a, 'changed');
    const left = await tree(a, 'left');
    await steps([a, b]);

    await restore(a, early.folder);
    await append(a, changed.note, 'A-changed');
    await purge(b, early.folder, 'folder');
    await purge(b, changed.folder, 'folder');
    await purge(b, left.folder, 'folder');
    await steps([b, a]);
    if (!folders(a).some((f) => f.id === early.folder))
      problems.push('a: lost the folder it restored before b deleted it');

    await restore(a, late.folder);
    await purge(b, late.folder, 'folder');
    await step(a);
    await steps([b, a, b, a]);

    return {
      notes: [
        ...[early, late].flatMap((t) => {
          const name = t === early ? 'early' : 'late';
          return [
            {
              title: `SL ${name} note`,
              id: t.note,
              at: `/SL ${name}`,
              marks: [`SEED-${name} note`, `IMG-${name}`],
              images: [t.image!],
              imageCount: 1
            },
            {
              title: `SL ${name} deep`,
              id: t.deep,
              at: `/SL ${name}/SL ${name} sub`,
              marks: [`SEED-${name} deep`]
            }
          ];
        }),
        {
          title: 'SL changed note',
          id: changed.note,
          at: '/',
          marks: ['SEED-changed note', 'A-changed']
        }
      ],
      folders: ['early', 'late'].flatMap((name) => [
        { name: `SL ${name}`, at: `/SL ${name}` },
        { name: `SL ${name} sub`, at: `/SL ${name}/SL ${name} sub` }
      ])
    };
  }
);
