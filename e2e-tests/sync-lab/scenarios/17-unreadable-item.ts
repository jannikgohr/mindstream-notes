// A member of the shared folder F writes two items nobody can read: one over
// the note N2 in F/S, one new. Everyone keeps syncing F, the file tree marks
// both, and the owner puts N2's last readable version back. r may only read F
// and sees the marks without a way to recover.
//   N1: edited by a1 and m after the bad writes, with both edits.
//   N2: back with its seed text everywhere, its mark gone.
//   N3: made by a1 after the bad writes, reaches everyone.
//   The new item has no readable version and stays marked on F.
import {
  accept,
  append,
  createFolder,
  createNote,
  seededNotes,
  share
} from '../helpers/data.js';
import { scenario } from '../helpers/scenario.js';
import { online, steps } from '../helpers/sync.js';
import { waitForClientReady } from '../../app/helpers/harness.js';
import type { Device } from '../lab.js';

interface Quarantined {
  uid: string;
  note_id: string | null;
  space_top: string | null;
  writable: boolean;
}

const quarantined = (d: Device) => d.invoke<Quarantined[]>('quarantine_list');

/** The rows the file tree marks, once the UI shows exactly `want`. */
async function marks(d: Device, want: string[]) {
  let found: string[] = [];
  try {
    await d.client.waitUntil(
      async () => {
        found = (
          await d.client.execute(() =>
            Array.from(
              document.querySelectorAll('[data-quarantine-marker]'),
              (el) => el.getAttribute('data-quarantine-marker') ?? ''
            )
          )
        ).sort();
        return found.join() === [...want].sort().join();
      },
      { timeout: 15_000, interval: 250 }
    );
  } catch {
    // Reported by the caller from what was found.
  }
  return found;
}

/** What the open dialog lists, once it lists anything. */
async function dialogText(d: Device) {
  let seen = { items: 0, recover: 0 };
  try {
    await d.client.waitUntil(
      async () => {
        seen = await d.client.execute(() => ({
          items: document.querySelectorAll('[data-quarantined-item]').length,
          recover: Array.from(
            document.querySelectorAll('[data-quarantined-item] button')
          ).filter((b) => b.textContent?.trim() === 'Recover from history')
            .length
        }));
        return seen.items > 0;
      },
      { timeout: 15_000, interval: 250 }
    );
  } catch {
    // Reported by the caller.
  }
  return seen;
}

/** Click the element `selector` finds. */
async function click(d: Device, selector: string) {
  await d.client.execute((sel: string) => {
    document.querySelector<HTMLElement>(sel)?.click();
  }, selector);
}

await scenario(
  { devices: { a1: 'owner', m: 'member', r: 'reader' } },
  async ({ d: { a1, m, r }, devices, accounts, problems }) => {
    const f = await createFolder(a1, 'SL F');
    const s = await createFolder(a1, 'SL S', f);
    const ids = {
      ...(await seededNotes(a1, f, ['N1'])),
      ...(await seededNotes(a1, s, ['N2']))
    };
    await steps([a1]);
    await share(a1, f, accounts.member.username);
    await share(a1, f, accounts.reader.username, 'read_only');
    await steps([a1]);
    await accept(m);
    await accept(r);
    await steps([m, r, a1, m, r]);

    const [{ space_id: space }] = m.query<{ space_id: string }>(
      'SELECT space_id FROM collections WHERE id = ?',
      f
    );
    const [overN2, fresh] = await online(m, async () => [
      await m.invoke<string>('e2e_write_unreadable', {
        space,
        noteId: ids.N2
      }),
      await m.invoke<string>('e2e_write_unreadable', { space, noteId: null })
    ]);

    // Every sync goes through: a failed one throws out of step().
    await steps(devices, 2);
    await append(a1, ids.N1, 'A1-N1');
    await append(m, ids.N1, 'M-N1');
    const n3 = await createNote(a1, 'SL N3', f);
    await append(a1, n3, 'A1-N3');
    await steps(devices, 2);

    for (const d of devices) {
      const list = await quarantined(d);
      const uids = list.map((item) => item.uid).sort();
      if (uids.join() !== [overN2, fresh].sort().join()) {
        problems.push(`${d.name}: set aside ${JSON.stringify(uids)}`);
      }
      const n2 = list.find((item) => item.uid === overN2);
      if (n2?.note_id !== ids.N2) {
        problems.push(`${d.name}: N2's item does not name N2`);
      }
      const other = list.find((item) => item.uid === fresh);
      if (other?.note_id !== null || other?.space_top !== f) {
        problems.push(`${d.name}: the new item is not placed on F`);
      }
      if (list.some((item) => item.writable !== (d !== r))) {
        problems.push(`${d.name}: wrong write access in the list`);
      }
      // Rows made through commands reach the tree only with its next load.
      await d.client.refresh();
      await waitForClientReady(d.client, `tree:${d.name}`);
      // The owner has F in Home. Members have it only in Shared, so in
      // Home the entry that leads there carries the marks. F is closed in a
      // new profile and carries both; opened, the mark of N2 moves down to S.
      const views: Array<[string, string[]]> =
        d === a1
          ? [
              ['home', [`folder:${f}`]],
              ['open F', [`folder:${f}`, `folder:${s}`]]
            ]
          : [
              ['home', ['nav:shared']],
              ['shared', [`folder:${f}`]],
              ['open F', [`folder:${f}`, `folder:${s}`]]
            ];
      for (const [view, want] of views) {
        if (view === 'shared') await click(d, '[aria-label="Shared"]');
        if (view === 'open F') {
          // The mark says what it is about, and offers recovery only to
          // someone who may write to F.
          await click(d, `[data-quarantine-marker="folder:${f}"]`);
          const dialog = await dialogText(d);
          const offers = d === r ? 0 : 2;
          if (dialog.items !== 2 || dialog.recover !== offers) {
            problems.push(
              `${d.name}: the dialog shows ${JSON.stringify(dialog)}`
            );
          }
          await click(d, '[role="dialog"] [aria-label="Close"]');
          await d.client.execute((name: string) => {
            Array.from(
              document.querySelectorAll<HTMLElement>('[data-file-tree-node]')
            )
              .find((el) => el.textContent?.trim() === name)
              ?.click();
          }, 'SL F');
        }
        const shown = await marks(d, want);
        if (shown.join() !== [...want].sort().join()) {
          problems.push(
            `${d.name}: in ${view} the tree marks ${JSON.stringify(shown)}`
          );
        }
      }
    }

    // The reader may not put anything back.
    const refused = await online(r, () =>
      r
        .invoke('quarantine_restore', {
          space,
          uid: overN2,
          etag: 'any'
        })
        .then(
          () => false,
          () => true
        )
    );
    if (!refused) problems.push('r: restored in a folder it may only read');

    // The owner looks through N2's history and puts it back.
    const found = await online(a1, () =>
      a1.invoke<{ etag: string; label: string; current: boolean } | null>(
        'quarantine_find_readable',
        { space, uid: overN2 }
      )
    );
    if (found?.label !== 'SL N2' || found.current) {
      problems.push(`a1: found ${JSON.stringify(found)} for N2`);
    } else {
      await online(a1, () =>
        a1.invoke('quarantine_restore', {
          space,
          uid: overN2,
          etag: found.etag
        })
      );
    }
    const none = await online(a1, () =>
      a1.invoke('quarantine_find_readable', { space, uid: fresh })
    );
    if (none !== null) {
      problems.push(`a1: found ${JSON.stringify(none)} for the new item`);
    }
    await steps(devices, 2);
    for (const d of devices) {
      const left = (await quarantined(d)).map((item) => item.uid);
      if (left.join() !== fresh) {
        problems.push(`${d.name}: still set aside ${JSON.stringify(left)}`);
      }
    }

    return {
      notes: [
        {
          title: 'SL N1',
          id: ids.N1,
          at: 'S:/SL F',
          marks: ['SEED-N1', 'A1-N1', 'M-N1']
        },
        {
          title: 'SL N2',
          id: ids.N2,
          at: 'S:/SL F/SL S',
          marks: ['SEED-N2']
        },
        { title: 'SL N3', id: n3, at: 'S:/SL F', marks: ['A1-N3'] }
      ],
      folders: [
        { name: 'SL F', at: 'S:/SL F' },
        { name: 'SL S', at: 'S:/SL F/SL S' }
      ]
    };
  }
);
