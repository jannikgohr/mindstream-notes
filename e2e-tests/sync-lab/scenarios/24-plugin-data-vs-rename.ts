// Two synced notes carry Journal's day mark. a1 removes the marks in the note
// details while a2 renames one note and trashes the other. A change to a
// plugin's data is not a rename or a move: a2's changes stand on both
// devices, and the marks are gone on both.
import * as Y from 'yjs';
import type { Device } from '../lab.js';
import { trash } from '../helpers/data.js';
import { say } from '../helpers/log.js';
import { scenario } from '../helpers/scenario.js';
import { step, steps } from '../helpers/sync.js';

const JOURNAL = 'com.mindstream.journal';

async function dailyNote(d: Device, title: string, day: string) {
  const note = await d.invoke<{
    id?: string;
    summary?: { id: string };
  }>('create_note', {
    input: {
      title,
      body: '',
      parent_collection_id: null,
      note_kind: 'markdown',
      plugin_data: {
        plugin_id: JOURNAL,
        entries: { day: JSON.stringify(day) }
      }
    }
  });
  return note.id ?? note.summary!.id;
}

/** Journal's `day` on the note, as the JSON text it keeps. */
function day(d: Device, id: string) {
  const [row] = d.query<{ state: Uint8Array | null }>(
    'SELECT plugin_data_state AS state FROM notes WHERE id = ?',
    id
  );
  if (!row?.state) return null;
  const doc = new Y.Doc();
  Y.applyUpdate(doc, row.state);
  const value = doc.getMap<string>(JOURNAL).get('day') ?? null;
  doc.destroy();
  return value;
}

await scenario(
  { devices: { a1: 'owner', a2: 'owner' } },
  async ({ d: { a1, a2 }, problems }) => {
    const days = (label: string, want: string) => {
      for (const d of [a1, a2]) {
        const got = `${day(d, renamed)} ${day(d, trashed)}`;
        say(`${label}, ${d.name}: ${got}`);
        if (got !== want) problems.push(`${label}, ${d.name}: days ${got}`);
      }
    };

    const renamed = await dailyNote(a1, 'SL R', '2026-12-08');
    const trashed = await dailyNote(a1, 'SL T', '2026-12-09');
    await step(a1);
    await step(a2);
    days('marked', '"2026-12-08" "2026-12-09"');

    for (const noteId of [renamed, trashed])
      await a1.invoke('note_data_remove', { noteId, pluginId: JOURNAL });
    await a2.invoke('save_note', {
      input: { id: renamed, title: 'SL R renamed' }
    });
    await trash(a2, trashed);

    await steps([a2, a1, a2]);
    days('marks removed', 'null null');

    return {
      notes: [
        { title: 'SL R renamed', id: renamed, at: '/' },
        { title: 'SL T', id: trashed, at: '/ [trashed]' }
      ]
    };
  }
);
