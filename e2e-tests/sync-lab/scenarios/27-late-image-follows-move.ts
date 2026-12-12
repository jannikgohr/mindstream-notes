// An image another device adds to a note this device already moved reaches
// the note's new space with this device's next sync. a1 moves N from the
// vault into the shared folder F; before either syncs, a2 adds the image X
// to N in the vault. a2 syncs first, then a1.
//   The member sees X in N right after a1's sync, before a2 syncs again.
//   In the end N shows X on every device, and F holds one item for X.
import type { Device } from '../lab.js';
import {
  accept,
  appendImage,
  createFolder,
  moveNote,
  seededNotes,
  share
} from '../helpers/data.js';
import { scenario } from '../helpers/scenario.js';
import { step, steps } from '../helpers/sync.js';

/** How many bytes the webview gets for `asset` as the note `note` shows it. */
async function served(d: Device, note: string, asset: string) {
  return d.client.executeAsync(
    (noteId: string, id: string, done: (n: number) => void) => {
      fetch(`mindstream://localhost/${noteId}/${id}`)
        .then((r) => (r.ok ? r.arrayBuffer() : new ArrayBuffer(0)))
        .then((b) => done(b.byteLength))
        .catch(() => done(-1));
    },
    note,
    asset
  );
}

await scenario(
  { devices: { a1: 'owner', a2: 'owner', m: 'member' }, fresh: 'owner' },
  async ({ d: { a1, a2, m }, accounts, problems }) => {
    const f = await createFolder(a1, 'SL F');
    const ids = await seededNotes(a1, null, ['N']);
    await step(a1);
    await share(a1, f, accounts.member.username);
    await step(a1);
    await accept(m);
    await steps([m, a1, a2, m]);

    await moveNote(a1, ids.N, f);
    const x = await appendImage(a2, ids.N, '#842949', 'IMG-LATE');
    await step(a2);
    await step(a1);
    await step(m);

    for (const d of [a1, m]) {
      const size = await served(d, ids.N, x);
      if (size <= 0)
        problems.push(
          `${d.name}: N's image is not served before a2 syncs again (${size})`
        );
    }

    await steps([a2, a1, m], 2);

    for (const d of [a1, a2, m]) {
      const size = await served(d, ids.N, x);
      if (size <= 0)
        problems.push(`${d.name}: N's image is not served (${size})`);
      const items = d.query<{ live: number }>(
        `SELECT count(*) AS live FROM sync_items
          WHERE kind = 'asset' AND row_id = ? AND state = 'live'
            AND space_id = (SELECT space_id FROM notes WHERE id = ?)`,
        x,
        ids.N
      )[0];
      if (items.live !== 1)
        problems.push(`${d.name}: F has ${items.live} live items for X`);
    }

    return {
      notes: [
        {
          title: 'SL N',
          id: ids.N,
          at: 'S:/SL F',
          marks: ['SEED-N', 'IMG-LATE'],
          images: [x],
          imageCount: 1
        }
      ],
      folders: [{ name: 'SL F', at: 'S:/SL F' }]
    };
  }
);
