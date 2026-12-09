// A member edits notes offline that the owner then takes out of the shared
// folder F in different ways. m can write to F and G and only read R.
//   D1 (images) purged: m's edit wins over the delete, and D1 comes back
//   in F under its id, with its images, on every device.
//   D7 (image) moved to the owner's vault, Q7 moved into R: m cannot follow,
//   so its edit stays in F as a conflict copy with a new id; its image
//   keeps its id.
//   D2 trashed after m's edit: it stays in F, in the trash. Trashing is a
//   move, and the later move stands over m's unsent edit (documented), so
//   D2 stays in the trash with both edits.
//   D4 moved into G: m's edit merges into it.
//   D5 moved to the vault and back before m syncs: merges, same id.
//   D6 in subfolder F/S, and the owner moves S to the vault: m's edit goes
//   to m's own vault as "(unsynced, from …)" (documented).
//   D8 in subfolder F/T, and the owner moves T into G: m's edit merges, and
//   D9, which m made in T while offline, goes along.
// m has D7 open, and types into it while it syncs: the tab moves to the
// copy with a notice, and what was typed is in the copy.
// a2, a second owner device, signs in only at the end.
import type { Device } from '../lab.js';
import { waitForClientReady } from '../../app/helpers/harness.js';
import {
  accept,
  append,
  appendImage,
  createFolder,
  createNote,
  moveFolder,
  moveNote,
  purge,
  seededNotes,
  share,
  trash
} from '../helpers/data.js';
import { scenario } from '../helpers/scenario.js';
import { signIn, step, steps } from '../helpers/sync.js';

/** Click the first element `selector` finds whose text is `text`. */
async function clickText(d: Device, selector: string, text: string, n = 1) {
  await d.client.waitUntil(
    () =>
      d.client.execute(
        (sel: string, want: string, clicks: number) => {
          const el = Array.from(
            document.querySelectorAll<HTMLElement>(sel)
          ).find((e) => e.textContent?.trim() === want);
          if (!el) return false;
          for (let i = 0; i < clicks; i++) el.click();
          if (clicks > 1)
            el.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
          return true;
        },
        selector,
        text,
        n
      ),
    { timeout: 15_000, interval: 250 }
  );
}

/** Open the note `title` of the shared folder `folder` in a tab. */
async function openShared(d: Device, folder: string, title: string) {
  await d.client.refresh();
  await waitForClientReady(d.client, `tree:${d.name}`);
  await clickText(d, 'button[aria-label]', 'Shared');
  await clickText(d, 'button[data-file-tree-node]', folder);
  await clickText(d, '[data-file-tree-node] button', title, 2);
  await d.client.waitUntil(
    () =>
      d.client.execute(
        () => !!document.querySelector('[data-note-editor] .ProseMirror')
      ),
    { timeout: 15_000, interval: 250 }
  );
}

/** Type `text` at the end of the open editor. */
async function typeAtEnd(d: Device, text: string) {
  await d.client.execute(() => {
    const editor = document.querySelector<HTMLElement>(
      '[data-note-editor] .ProseMirror'
    );
    editor?.focus();
    const range = document.createRange();
    if (editor) range.selectNodeContents(editor);
    range.collapse(false);
    const selection = window.getSelection();
    selection?.removeAllRanges();
    selection?.addRange(range);
  });
  await d.client.keys(['Enter', ...text]);
}

/** The note the open editor shows, its text, and the notices shown. */
async function openEditor(d: Device) {
  return d.client.execute(() => ({
    id: document
      .querySelector('[data-note-editor]')
      ?.getAttribute('data-note-editor'),
    text: document.querySelector('[data-note-editor] .ProseMirror')
      ?.textContent,
    notices: Array.from(
      document.querySelectorAll('[aria-live] *'),
      (el) => el.textContent ?? ''
    ).join(' ')
  }));
}

await scenario(
  { devices: { a1: 'owner', m: 'member', a2: null } },
  async ({ d: { a1, m, a2 }, accounts, problems }) => {
    const f = await createFolder(a1, 'SL F');
    const g = await createFolder(a1, 'SL G');
    const r = await createFolder(a1, 'SL R');
    const s = await createFolder(a1, 'SL S', f);
    const t = await createFolder(a1, 'SL T', f);
    const ids = {
      ...(await seededNotes(a1, f, ['D1', 'D2', 'D4', 'D5', 'D7', 'Q7'])),
      ...(await seededNotes(a1, s, ['D6'])),
      ...(await seededNotes(a1, t, ['D8']))
    };
    const seedImages = [
      await appendImage(a1, ids.D1, '#284972', 'IMG-A1-D1'),
      await appendImage(a1, ids.D7, '#6a4b17', 'IMG-A1-D7')
    ];
    await step(a1);
    for (const folder of [f, g])
      await share(a1, folder, accounts.member.username);
    await share(a1, r, accounts.member.username, 'read_only');
    await step(a1);
    await accept(m);
    await steps([m, a1, m]);

    for (const [key, id] of Object.entries(ids))
      await append(m, id, `M-${key}`);
    await appendImage(m, ids.D1, '#d9711e', 'IMG-M-D1');
    const d9 = await createNote(m, 'SL D9', t);
    await append(m, d9, 'M-D9');
    await openShared(m, 'SL F', 'SL D7');

    await trash(a1, ids.D1);
    await purge(a1, ids.D1);
    await trash(a1, ids.D2);
    await moveNote(a1, ids.D4, g);
    await append(a1, ids.D4, 'A1-D4');
    await moveNote(a1, ids.D5, null);
    await append(a1, ids.D5, 'A1-D5');
    await moveFolder(a1, s, null);
    await append(a1, ids.D6, 'A1-D6');
    await moveFolder(a1, t, g);
    await append(a1, ids.D8, 'A1-D8');
    await moveNote(a1, ids.D7, null);
    await append(a1, ids.D7, 'A1-D7');
    await moveNote(a1, ids.Q7, r);
    await append(a1, ids.Q7, 'A1-Q7');
    await step(a1);
    await moveNote(a1, ids.D5, f);
    await step(a1);

    await typeAtEnd(m, 'M-TYPED-D7');
    await steps([m], 4);
    let open = await openEditor(m);
    await m.client
      .waitUntil(
        async () => {
          open = await openEditor(m);
          return open.id !== ids.D7 && !!open.text?.includes('M-TYPED-D7');
        },
        { timeout: 15_000, interval: 250 }
      )
      .catch(() => {
        problems.push(`m: the open tab did not carry on in the copy of D7`);
      });
    if (!open.notices.includes("can't follow")) {
      problems.push('m: no notice said why the tab moved to a copy');
    }
    await steps([a1, m], 4);
    await signIn(a2, accounts.owner);
    await steps([a2, a1, m], 3);

    const owners = ['a1', 'a2'];
    return {
      notes: [
        {
          title: 'SL D1',
          id: ids.D1,
          at: 'S:/SL F',
          marks: ['M-D1', 'IMG-A1-D1', 'IMG-M-D1'],
          images: seedImages.slice(0, 1),
          imageCount: 2
        },
        {
          title: 'SL D2',
          id: ids.D2,
          at: 'S:/SL F [trashed]',
          marks: ['SEED-D2', 'M-D2']
        },
        {
          title: 'SL D4',
          id: ids.D4,
          at: 'S:/SL G',
          marks: ['SEED-D4', 'A1-D4', 'M-D4']
        },
        {
          title: 'SL D5',
          id: ids.D5,
          at: 'S:/SL F',
          marks: ['SEED-D5', 'A1-D5', 'M-D5']
        },
        {
          title: 'SL D6',
          id: ids.D6,
          at: '/SL S',
          seen: owners,
          marks: ['SEED-D6', 'A1-D6'],
          absent: ['M-D6']
        },
        {
          title: 'SL D6 (unsynced, from SL F)',
          at: '/',
          seen: ['m'],
          marks: ['M-D6']
        },
        {
          title: 'SL D7',
          id: ids.D7,
          at: '/',
          seen: owners,
          marks: ['SEED-D7', 'A1-D7', 'IMG-A1-D7'],
          absent: ['M-D7'],
          images: [seedImages[1]]
        },
        {
          title: 'SL D7',
          copy: true,
          notId: ids.D7,
          at: 'S:/SL F',
          marks: ['M-D7', 'M-TYPED-D7', 'IMG-A1-D7'],
          images: [seedImages[1]],
          imageCount: 1
        },
        {
          title: 'SL Q7',
          id: ids.Q7,
          at: 'S:/SL R',
          marks: ['SEED-Q7', 'A1-Q7'],
          absent: ['M-Q7']
        },
        {
          title: 'SL Q7',
          copy: true,
          notId: ids.Q7,
          at: 'S:/SL F',
          marks: ['M-Q7']
        },
        {
          title: 'SL D8',
          id: ids.D8,
          at: 'S:/SL G/SL T',
          marks: ['SEED-D8', 'A1-D8', 'M-D8']
        },
        { title: 'SL D9', id: d9, at: 'S:/SL G/SL T', marks: ['M-D9'] }
      ],
      folders: [
        { name: 'SL F', at: 'S:/SL F' },
        { name: 'SL G', at: 'S:/SL G' },
        { name: 'SL R', at: 'S:/SL R' },
        { name: 'SL S', at: '/SL S', seen: owners },
        { name: 'SL T', at: 'S:/SL G/SL T' }
      ]
    };
  }
);
