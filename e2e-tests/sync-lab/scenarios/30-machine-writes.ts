// A change to a plugin's data that waits to be sent is not an edit of the
// note. a1 has one in X, and an unsent Kanban card in K, when a2 deletes both
// notes for good. m has one in P, and an unsent card in Q, when a1 removes m
// from the shared folder F.
//   Expect X gone on a1 and a2, and K back on both with the card.
//   Expect no "(unsynced, from SL F)" note of P on m, and one of Q in
//   the trash.
import type { Device } from '../lab.js';
import {
  accept,
  addCard,
  createFolder,
  purge,
  removeMember,
  share
} from '../helpers/data.js';
import { scenario } from '../helpers/scenario.js';
import { steps } from '../helpers/sync.js';

const JOURNAL = 'com.mindstream.journal';

async function markedNote(d: Device, title: string, parent: string | null) {
  const note = await d.invoke<{ id?: string; summary?: { id: string } }>(
    'create_note',
    {
      input: {
        title,
        body: '',
        parent_collection_id: parent,
        note_kind: 'kanban',
        plugin_data: {
          plugin_id: JOURNAL,
          entries: { day: JSON.stringify('2026-12-24') }
        }
      }
    }
  );
  const id = note.id ?? note.summary!.id;
  await addCard(d, id, 'CARD-1');
  return id;
}

const unsent = (d: Device, id: string) =>
  d.query('SELECT 1 FROM notes WHERE id = ? AND rev > pushed_rev', id).length;

await scenario(
  { devices: { a1: 'owner', a2: 'owner', m: 'member' }, fresh: 'owner' },
  async ({ d: { a1, a2, m }, accounts, problems }) => {
    const f = await createFolder(a1, 'SL F');
    await steps([a1]);
    await share(a1, f, accounts.member.username);
    await steps([a1]);
    await accept(m);
    const ids = {
      X: await markedNote(a1, 'SL X', null),
      K: await markedNote(a1, 'SL K', null),
      P: await markedNote(a1, 'SL P', f),
      Q: await markedNote(a1, 'SL Q', f)
    };
    await steps([a1, a2, m]);

    for (const [d, data, card] of [
      [a1, ids.X, ids.K],
      [m, ids.P, ids.Q]
    ] as const) {
      await d.invoke('note_data_remove', { noteId: data, pluginId: JOURNAL });
      await addCard(d, card, 'CARD-2');
      for (const id of [data, card])
        if (!unsent(d, id)) problems.push(`${d.name}: nothing waits in ${id}`);
    }
    await purge(a2, ids.X);
    await purge(a2, ids.K);
    await steps([a2]);
    await removeMember(a1, f, accounts.member.username);
    await steps([a1, a2, m], 3);

    const owners = ['a1', 'a2'];
    return {
      notes: [
        {
          title: 'SL K',
          id: ids.K,
          at: '/',
          seen: owners,
          marks: ['CARD-1', 'CARD-2']
        },
        { title: 'SL P', id: ids.P, at: 'S:/SL F', seen: owners },
        {
          title: 'SL Q',
          id: ids.Q,
          at: 'S:/SL F',
          seen: owners,
          absent: ['CARD-2']
        },
        {
          title: 'SL Q (unsynced, from SL F)',
          notId: ids.Q,
          at: '/ [trashed]',
          seen: ['m'],
          marks: ['CARD-1', 'CARD-2']
        }
      ],
      folders: [{ name: 'SL F', at: 'S:/SL F', seen: owners }]
    };
  }
);
