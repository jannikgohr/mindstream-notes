// A member makes a note from a template of a shared folder T before the
// template's image is there. The template names it already: the live room
// brings a note's text ahead of the image, and a2 sends that text first.
//   a1 adds the image X to the template P. a2 has the text and syncs.
//   m makes the notes V (in its vault) and W (in T) from P.
//   Then a1 syncs X.
// V and W show the image on every device that has them, V as one copy of its
// own in m's vault, and stay when P is gone.
import type { Device } from '../lab.js';
import {
  accept,
  appendImage,
  createFolder,
  purge,
  seededNotes,
  share,
  trash
} from '../helpers/data.js';
import { row } from '../helpers/read.js';
import { scenario } from '../helpers/scenario.js';
import { step, steps } from '../helpers/sync.js';

async function fromTemplate(
  d: Device,
  source: string,
  title: string,
  parent: string | null
) {
  const template = row(d, source)!;
  const note = await d.invoke<{ id: string }>('create_note', {
    input: {
      title,
      body: template.body,
      parent_collection_id: parent,
      note_kind: 'markdown'
    },
    sourceNoteId: source
  });
  return note.id;
}

await scenario(
  {
    devices: { a1: 'owner', a2: 'owner', m1: 'member', m2: 'member' }
  },
  async ({ d: { a1, a2, m1, m2 }, accounts, problems }) => {
    const t = await createFolder(a1, 'SL T');
    const { P } = await seededNotes(a1, t, ['P']);
    await step(a1);
    await share(a1, t, accounts.member.username);
    await step(a1);
    await accept(m1);
    await steps([m1, m2, a1, a2]);

    const x = await appendImage(a1, P, '#842949', 'IMG-LATE');
    const typed = row(a1, P)!;
    await a2.invoke('save_note', {
      input: {
        id: P,
        body: typed.body,
        yrs_state: Array.from(typed.yrs_state!)
      }
    });
    await step(a2);
    await step(m1);
    const has = m1.query('SELECT id FROM assets WHERE id = ?', x).length;
    if (has) problems.push('m1 had the image already; nothing was shown');

    const v = await fromTemplate(m1, P, 'SL V', null);
    const w = await fromTemplate(m1, P, 'SL W', t);
    await step(m1);
    await step(a1);
    await steps([m1, m2, a1, a2], 2);
    await trash(a1, P);
    await purge(a1, P);
    await steps([a1, m1, m2, a2], 2);

    const copies = m2.query<{ n: number }>(
      `SELECT count(*) AS n FROM sync_items
        WHERE kind = 'asset' AND row_id = ? AND state = 'live'
          AND space_id = 'vault'`,
      x
    )[0].n;
    if (copies !== 1) problems.push(`m2: the vault has ${copies} items for X`);

    const shows = {
      marks: ['SEED-P', 'IMG-LATE'],
      images: [x],
      imageCount: 1
    };
    return {
      notes: [
        { title: 'SL V', id: v, at: '/', seen: ['m1', 'm2'], ...shows },
        { title: 'SL W', id: w, at: 'S:/SL T', ...shows }
      ],
      folders: [{ name: 'SL T', at: 'S:/SL T' }]
    };
  }
);
