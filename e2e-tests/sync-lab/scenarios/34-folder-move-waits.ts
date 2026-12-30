// a1 moves folders into the shared folder T while a2 renames them. a2's sync
// starts first and a1's a few ms later, so a2's rename goes up after a1's
// pull and before a1's move is through: the folder has to wait for a1's next
// sync. What is in it waits too, however deep. Sent without it, the member
// has the notes at the top of T, and they stay there.
//
// The leads sweep the window, as in 26-push-retry-vs-move. The scenario also
// fails if no round met one.
import type { Device } from '../lab.js';
import type { ExpectedFolder, ExpectedNote } from '../helpers/expect.js';
import {
  accept,
  createFolder,
  moveFolder,
  seededNotes,
  share
} from '../helpers/data.js';
import { log, pause, say } from '../helpers/log.js';
import { folders, row, where } from '../helpers/read.js';
import { scenario } from '../helpers/scenario.js';
import { online, step, steps } from '../helpers/sync.js';

/** a2's sync starts this many ms before a1's. */
const LEADS = Array.from({ length: 20 }, (_, k) => k * 3);

const folder = (d: Device, id: string) => folders(d).find((f) => f.id === id);

await scenario(
  { devices: { a1: 'owner', a2: 'owner', m: 'member' }, fresh: 'owner' },
  async ({ d: { a1, a2, m }, accounts, problems }) => {
    const t = await createFolder(a1, 'SL T');
    const rounds = [];
    for (const k of LEADS.keys()) {
      const f = await createFolder(a1, `SL F${k}`);
      const s = await createFolder(a1, `SL S${k}`, f);
      rounds.push({
        f,
        ...(await seededNotes(a1, f, ['N'])),
        ...(await seededNotes(a1, s, ['M']))
      });
    }
    await step(a1);
    await share(a1, t, accounts.member.username);
    await step(a1);
    await accept(m);
    await steps([m, a1, a2, m]);

    let waited = 0;
    const notes: ExpectedNote[] = [];
    const placed: ExpectedFolder[] = [{ name: 'SL T', at: 'S:/SL T' }];
    for (const [k, lead] of LEADS.entries()) {
      const { f, N, M } = rounds[k];
      await moveFolder(a1, f, t);
      await a2.invoke('update_collection', {
        input: { id: f, name: `SL F${k} renamed` }
      });
      const first = online(a2, () => a2.invoke('sync_now'));
      await pause(lead);
      await Promise.all([first, online(a1, () => a1.invoke('sync_now'))]);

      const waits = folder(a1, f)?.unsent === 1;
      if (waits) waited++;
      await step(m);
      const here = folder(m, f);
      log('round', { k, lead, waits, member: here?.name });
      for (const id of [N, M]) {
        const note = row(m, id);
        if (note && !here)
          problems.push(
            `round ${k}: m has a note without its folder, at ${where(m, note)}`
          );
      }
      await steps([a1, a2, m, a1]);

      const name = folder(a1, f)!.name;
      const at = `S:/SL T/${name}`;
      placed.push({ name, at }, { name: `SL S${k}`, at: `${at}/SL S${k}` });
      notes.push(
        { title: 'SL N', id: N, at, marks: ['SEED-N'] },
        { title: 'SL M', id: M, at: `${at}/SL S${k}`, marks: ['SEED-M'] }
      );
    }
    say(`the folder waited in ${waited} of ${LEADS.length} rounds`);
    if (!waited) problems.push('no round hit the window; nothing was shown');

    return { notes, folders: placed };
  }
);
