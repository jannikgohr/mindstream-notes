// Note history tells edits that arrived through sync from edits made here.
// a1 writes, a2 pulls: each pulled change is a remote version on a2. An edit
// a2 saves is its own, and a pull over an edit a2 has not captured yet
// leaves that window to a2.
import type { Device } from '../lab.js';
import { append, createNote } from '../helpers/data.js';
import { say } from '../helpers/log.js';
import { scenario } from '../helpers/scenario.js';
import { step, steps } from '../helpers/sync.js';

const history = (d: Device, id: string) =>
  d
    .query<{
      action: string;
      origin: string;
    }>(
      `SELECT action, origin FROM note_versions WHERE note_id = ?
        ORDER BY created, rowid`,
      id
    )
    .map((v) => `${v.action}/${v.origin}`);

/** What the editors do once edits stop: capture the saved state as local. */
const captureHere = (d: Device, noteId: string) =>
  d.invoke('capture_current_note_version', {
    noteId,
    action: 'edited',
    origin: 'local',
    refVersionId: null
  });

await scenario(
  { devices: { a1: 'owner', a2: 'owner' } },
  async ({ d: { a1, a2 }, problems }) => {
    const check = (label: string, want: string[]) => {
      const got = history(a2, id);
      say(`${label}: ${got.join(', ')}`);
      if (got.join() !== want.join())
        problems.push(
          `${label}: want ${want.join(', ')}, got ${got.join(', ')}`
        );
    };

    const id = await createNote(a1, 'SL H', null);
    await append(a1, id, 'A1-1');
    await step(a1);
    await step(a2);
    check('pulled new note', ['created/remote']);

    await append(a1, id, 'A1-2');
    await step(a1);
    await step(a2);
    check('pulled edit', ['created/remote', 'edited/remote']);

    await append(a2, id, 'A2-1');
    await captureHere(a2, id);
    check('edit here', ['created/remote', 'edited/remote', 'edited/local']);

    await append(a2, id, 'A2-2');
    await append(a1, id, 'A1-3');
    await step(a1);
    await step(a2);
    check('pull over an edit here', [
      'created/remote',
      'edited/remote',
      'edited/local'
    ]);
    await captureHere(a2, id);
    check('that window captured', [
      'created/remote',
      'edited/remote',
      'edited/local',
      'edited/local'
    ]);

    await steps([a1, a2, a1]);

    return {
      notes: [
        {
          title: 'SL H',
          id,
          at: '/',
          marks: ['A1-1', 'A1-2', 'A1-3', 'A2-1', 'A2-2']
        }
      ]
    };
  }
);
