// sync-3#13. a1 moves one note into a folder, trashes a second and renames a
// third; a2 adds a line to all three. a1's sync starts first and a2's a few
// ms later, so a1's revisions go up after a2's pull and before a2's push is
// through: a2's push meets them as unseen, or its transaction fails, and it
// merges onto them (`conflicts_resolved` in its report). A pull of them
// would let the later move place the row and bring its trash state, and keep
// a2's name (docs/internal/limitations.md), so the move and the trash must
// stand on both devices and both lines must be there. The rename is only
// logged and must agree on both devices: under the pull's rule a2's unsent
// edit keeps its name or not depending on which sync goes first.
//
// The leads sweep the window. A round whose a2 push met nothing shows
// nothing about the retry; the scenario also fails if no round met one.
import type { Device } from '../lab.js';
import type { ExpectedNote } from '../helpers/expect.js';
import {
  append,
  createFolder,
  createNote,
  moveNote,
  trash
} from '../helpers/data.js';
import { log, pause, say } from '../helpers/log.js';
import { inTrash, row } from '../helpers/read.js';
import { scenario } from '../helpers/scenario.js';
import { step, steps } from '../helpers/sync.js';

/**
 * a1's sync starts this many ms before a2's. A sync here takes some tens of
 * ms, so the window is a few ms wide; the rounds sweep it.
 */
const LEADS = Array.from({ length: 30 }, (_, k) => k * 2);

const t0 = Date.now();
async function sync(d: Device) {
  d.online();
  const start = Date.now() - t0;
  try {
    const report = await d.invoke<{ conflicts_resolved?: number }>('sync_now');
    return { ...report, start, end: Date.now() - t0 };
  } finally {
    d.offline();
  }
}

await scenario(
  { devices: { a1: 'owner', a2: 'owner' } },
  async ({ d: { a1, a2 }, problems }) => {
    const folder = await createFolder(a1, 'SL Into');
    const rounds = [];
    for (const [k] of LEADS.entries()) {
      rounds.push({
        moved: await createNote(a1, `SL M${k}`, null),
        trashed: await createNote(a1, `SL T${k}`, null),
        renamed: await createNote(a1, `SL R${k}`, null)
      });
    }
    await step(a1);
    await step(a2);

    let met = 0;
    const expected: ExpectedNote[] = [];
    for (const [k, lead] of LEADS.entries()) {
      const { moved, trashed, renamed } = rounds[k];
      await moveNote(a1, moved, folder);
      await trash(a1, trashed);
      await a1.invoke('save_note', {
        input: { id: renamed, title: `SL R${k} renamed` }
      });
      for (const id of [moved, trashed, renamed])
        await append(a2, id, `A2-${k}`);

      const first = sync(a1);
      await pause(lead);
      const [r1, r2] = await Promise.all([first, sync(a2)]);
      log('round', { k, lead, a1: r1, a2: r2 });
      await steps([a1, a2, a1]);

      const merged = (r2.conflicts_resolved ?? 0) > 0;
      if (merged) met++;
      for (const d of [a1, a2]) {
        const [m, t, r] = [moved, trashed, renamed].map((id) => row(d, id));
        say(
          `round ${k} (a1 ${lead} ms before a2, a2 merged ${merged}), ${d.name}: ` +
            JSON.stringify({
              movedInto: m?.parent_collection_id === folder,
              trashed: !!t && inTrash(d, t),
              renamedTitle: r?.title
            })
        );
      }
      const marks = [`A2-${k}`];
      expected.push(
        { title: `SL M${k}`, id: moved, at: '/SL Into', marks },
        { title: `SL T${k}`, id: trashed, at: '/ [trashed]', marks },
        { title: row(a1, renamed)!.title, id: renamed, at: '/', marks }
      );
    }
    say(
      `a2's push merged onto a1's revisions in ${met} of ${LEADS.length} rounds`
    );
    if (!met) problems.push('no round hit the window; nothing was shown');

    return {
      notes: expected,
      folders: [{ name: 'SL Into', at: '/SL Into' }]
    };
  }
);
