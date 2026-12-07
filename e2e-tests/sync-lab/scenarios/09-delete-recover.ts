// a1 deletes three notes for good while a2 has unpushed edits to two of
// them. F is shared with an account that has no device here.
//   shared (in F, with an image) and vault: come back under their own ids,
//     the image too.
//   clean (no edit on a2): stays deleted.
// Then the split trash. m trashes a note of its vault, one in folder MS it
// shares with the owner and one in T, which the owner shares with m. m's own
// trash tab holds the first two, its Shared tab the third, and Empty trash
// deletes only the first two: T's note stays in everyone's trash.
import {
  accept,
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
import { nav, reload, waitInPage } from '../helpers/ui.js';
import type { Device } from '../lab.js';

/** Show trash tab `position` (1 is this account's own) and wait until it
 *  lists every note of `shown` and none of `hidden`. */
function trashTab(
  d: Device,
  position: 1 | 2,
  shown: string[],
  hidden: string[]
) {
  return waitInPage(
    d,
    `trash tab ${position} never listed ${shown} without ${hidden}`,
    (tab: number, want: string[], not: string[]) => {
      const button = document.querySelector<HTMLElement>(
        `[role="group"][aria-label="Trash"] > button:nth-child(${tab})`
      );
      if (!button) return false;
      if (button.getAttribute('aria-pressed') !== 'true') {
        button.click();
        return false;
      }
      document
        .querySelector<HTMLElement>(
          'button[aria-label="Expand all folders"]:not([disabled])'
        )
        ?.click();
      const listed = (id: string) =>
        !!document.querySelector(`[data-note-id="${id}"]`);
      return want.every(listed) && !not.some(listed);
    },
    position,
    shown,
    hidden
  );
}

await scenario(
  {
    devices: { a1: 'owner', a2: 'owner', m: 'mate' },
    accounts: ['member'],
    fresh: 'owner'
  },
  async ({ d: { a1, a2, m }, accounts, problems }) => {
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
    await steps([a2, a2]);
    const recovered = notes(a2).filter((r) => r.title === 'SL shared');
    if (
      recovered.length !== 1 ||
      recovered[0].id !== ids.shared ||
      !recovered[0].etebase_uid
    ) {
      problems.push('a2: the shared note did not go up again under its id');
    }
    await steps([a1, a2], 5);
    for (const d of [a1, a2]) {
      if (!row(d, ids.shared)) {
        problems.push(`${d.name}: the shared note did not come back`);
      }
    }

    const t = await createFolder(a1, 'SL T');
    const { t: theirs } = await seededNotes(a1, t, ['t']);
    await step(a1);
    await share(a1, t, accounts.mate.username);
    const ms = await createFolder(m, 'SL MS');
    const mine = {
      ...(await seededNotes(m, null, ['mvault'])),
      ...(await seededNotes(m, ms, ['mshared']))
    };
    await step(m);
    await share(m, ms, accounts.owner.username);
    await accept(m);
    await accept(a1);
    await steps([a1, m, a2, a1, m]);
    for (const id of [mine.mvault, mine.mshared, theirs]) await trash(m, id);
    await steps([m, a1, a2]);

    await reload(m);
    await nav(m, 'Trash');
    await trashTab(m, 1, [mine.mvault, mine.mshared], [theirs]);
    await trashTab(m, 2, [theirs], [mine.mvault, mine.mshared]);
    const emptyOnShared = await m.client.execute(() =>
      Array.from(document.querySelectorAll('button')).some(
        (b) => b.textContent?.trim() === 'Empty trash'
      )
    );
    if (emptyOnShared)
      problems.push('m: the Shared trash tab offers Empty trash');
    await trashTab(m, 1, [mine.mvault, mine.mshared], [theirs]);
    await waitInPage(m, 'no Empty trash button', () => {
      const button = Array.from(document.querySelectorAll('button')).find(
        (b) => b.textContent?.trim() === 'Empty trash'
      );
      button?.click();
      return !!button;
    });
    await waitInPage(m, 'Empty trash asked nothing', () => {
      const confirm = Array.from(
        document.querySelectorAll('[role="alertdialog"] button')
      ).find((b) => b.textContent?.trim() === 'Empty trash') as
        | HTMLElement
        | undefined;
      confirm?.click();
      return !!confirm;
    });
    await m.client.waitUntil(
      async () => !row(m, mine.mvault) && !row(m, mine.mshared),
      { timeout: 20_000, timeoutMsg: 'Empty trash left m its own notes' }
    );
    if (!row(m, theirs)?.trashed_at)
      problems.push('m: Empty trash took the note of the share m received');
    await steps([m, a1, a2, m, a1]);
    for (const d of [a1, a2]) {
      if (row(d, mine.mshared))
        problems.push(`${d.name}: kept the note m deleted from its share`);
    }

    return {
      notes: [
        {
          title: 'SL t',
          id: theirs,
          at: 'S:/SL T [trashed]',
          marks: ['SEED-t']
        },
        {
          title: 'SL shared',
          id: ids.shared,
          at: 'S:/SL F',
          seen: ['a1', 'a2'],
          marks: ['SEED-shared', 'IMG-shared', 'A2-shared'],
          images: [image],
          imageCount: 1
        },
        {
          title: 'SL vault',
          id: ids.vault,
          at: '/',
          seen: ['a1', 'a2'],
          marks: ['SEED-vault', 'A2-vault']
        }
      ],
      folders: [
        { name: 'SL F', at: 'S:/SL F', seen: ['a1', 'a2'] },
        { name: 'SL T', at: 'S:/SL T' },
        { name: 'SL MS', at: 'S:/SL MS' }
      ]
    };
  }
);
