// a1 deletes three notes for good while a2 has unpushed edits to two of
// them. F is shared with an account that has no device here.
//   shared (in F, with an image): comes back as a new note in F after one
//     extra sync, with its image under a new id.
//   vault: comes back under its own id.
//   clean (no edit on a2): stays deleted.
import {
  append,
  appendImage,
  createFolder,
  purge,
  seededNotes,
  share,
  trash
} from '../helpers/data.js';
import { notes, row } from '../helpers/read.js';
import { scenario } from '../helpers/scenario.js';
import { step, steps } from '../helpers/sync.js';

await scenario(
  {
    devices: { a1: 'owner', a2: 'owner' },
    accounts: ['member'],
    fresh: 'owner'
  },
  async ({ d: { a1, a2 }, devices, accounts, problems }) => {
    const f = await createFolder(a1, 'SL F');
    await share(a1, f, accounts.member.username);
    const ids = {
      ...(await seededNotes(a1, f, ['shared', 'clean'])),
      ...(await seededNotes(a1, null, ['vault']))
    };
    const image = await appendImage(a1, ids.shared, '#2a5f43', 'IMG-shared');
    await steps([a1, a2]);

    await append(a2, ids.shared, 'A2-shared');
    await append(a2, ids.vault, 'A2-vault');
    for (const id of Object.values(ids)) {
      await trash(a1, id);
      await purge(a1, id);
    }
    await step(a1);
    await step(a2);
    const waiting = row(a2, ids.shared);
    if (waiting?.released !== 2 || waiting.etebase_uid !== null) {
      problems.push(
        `a2: shared note did not wait a sync (released=${waiting?.released}, uid=${waiting?.etebase_uid})`
      );
    }
    await step(a2);
    const recovered = notes(a2).filter((r) => r.title === 'SL shared');
    if (
      recovered.length !== 1 ||
      recovered[0].id === ids.shared ||
      !recovered[0].etebase_uid
    ) {
      problems.push(
        'a2: shared note was not replaced and pushed on the second sync'
      );
    }
    await steps([a1, a2], 5);
    for (const d of devices) {
      if (d.query('SELECT id FROM assets WHERE id = ?', image).length) {
        problems.push(`${d.name}: the deleted note's image row remains`);
      }
    }

    return {
      notes: [
        {
          title: 'SL shared',
          notId: ids.shared,
          at: 'S:/SL F',
          marks: ['SEED-shared', 'IMG-shared', 'A2-shared'],
          imageCount: 1
        },
        {
          title: 'SL vault',
          id: ids.vault,
          at: '/',
          marks: ['SEED-vault', 'A2-vault']
        }
      ],
      folders: [{ name: 'SL F', at: 'S:/SL F' }]
    };
  }
);
