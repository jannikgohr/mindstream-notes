// An attachment keeps its id when the note that shows it moves to another
// space, and nothing in the note is rewritten. In the vault, N and S both
// show the image X, which N made, and N names X in its text too. a1 and a2
// both move N into the shared folder F before either syncs. a2 has N open
// and types into it after the move.
//   N ends in F showing X under its id, with its text whole, on every
//   device, the member's and a device that signs in at the end included.
//   S keeps X in the vault. F holds one item for X.
import type { Device } from '../lab.js';
import { waitForClientReady } from '../../app/helpers/harness.js';
import {
  accept,
  append,
  appendImage,
  createFolder,
  moveNote,
  seededNotes,
  share,
  showImage
} from '../helpers/data.js';
import { row, text } from '../helpers/read.js';
import { scenario } from '../helpers/scenario.js';
import { step, steps } from '../helpers/sync.js';

/** Open the vault note `title` in a tab. */
async function openNote(d: Device, title: string) {
  await d.client.refresh();
  await waitForClientReady(d.client, `tree:${d.name}`);
  await d.client.waitUntil(
    () =>
      d.client.execute((want: string) => {
        const el = Array.from(
          document.querySelectorAll<HTMLElement>('[data-file-tree-node] button')
        ).find((e) => e.textContent?.trim() === want);
        if (!el) return false;
        el.click();
        el.click();
        el.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
        return true;
      }, title),
    { timeout: 15_000, interval: 250 }
  );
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

/** Whether the open editor draws a loaded image. */
async function editorDrawsImage(d: Device) {
  return d.client.execute(() =>
    Array.from(
      document.querySelectorAll<HTMLImageElement>('[data-note-editor] img')
    ).some((img) => img.complete && img.naturalWidth === 4)
  );
}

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
    const ids = await seededNotes(a1, null, ['N', 'S']);
    const x = await appendImage(a1, ids.N, '#284972', 'IMG-N');
    const ref = `REF asset:mindstream/${x} END`;
    await append(a1, ids.N, ref);
    await showImage(a1, ids.S, x, 'IMG-S');
    await step(a1);
    await share(a1, f, accounts.member.username);
    await step(a1);
    await accept(m);
    await steps([m, a1, a2, m]);

    await openNote(a2, 'SL N');
    await moveNote(a1, ids.N, f);
    await append(a1, ids.N, 'A1-N');
    await moveNote(a2, ids.N, f);
    await typeAtEnd(a2, 'A2-TYPED');
    await a2.client.waitUntil(
      async () =>
        !!row(a2, ids.N) && text(row(a2, ids.N)!).includes('A2-TYPED'),
      { timeout: 15_000, interval: 250 }
    );
    if (!(await editorDrawsImage(a2)))
      problems.push('a2: the open editor lost the image after the move');

    await steps([a1, a2, m], 4);

    for (const d of [a1, a2, m]) {
      const size = await served(d, ids.N, x);
      if (size <= 0)
        problems.push(`${d.name}: N's image is not served (${size})`);
      const items = d.query<{ live: number; retiring: number }>(
        `SELECT sum(state = 'live') AS live, sum(state = 'retiring') AS retiring
           FROM sync_items WHERE kind = 'asset' AND row_id = ?
            AND space_id = (SELECT space_id FROM notes WHERE id = ?)`,
        x,
        ids.N
      )[0];
      if (items.live !== 1 || items.retiring !== 0)
        problems.push(
          `${d.name}: F has ${items.live} live and ${items.retiring} retiring items for X`
        );
    }
    for (const d of [a1, a2]) {
      if ((await served(d, ids.S, x)) <= 0)
        problems.push(`${d.name}: S's image is not served`);
    }

    return {
      notes: [
        {
          title: 'SL N',
          id: ids.N,
          at: 'S:/SL F',
          marks: ['SEED-N', 'IMG-N', ref, 'A1-N', 'A2-TYPED'],
          images: [x],
          imageCount: 1
        },
        {
          title: 'SL S',
          id: ids.S,
          at: '/',
          seen: ['a1', 'a2'],
          marks: ['SEED-S', 'IMG-S'],
          images: [x],
          imageCount: 1
        }
      ],
      folders: [{ name: 'SL F', at: 'S:/SL F' }]
    };
  }
);
