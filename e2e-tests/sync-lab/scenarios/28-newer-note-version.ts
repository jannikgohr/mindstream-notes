// A newer app writes Markdown notes of a version this one does not know
// (payload_schema 3, a Yjs state in another layout, a body). w plays that app
// by writing its own rows the way that app would push them. r runs this one.
//   N1: r renames and moves it without opening it. Both stand, and its
//   content and version stay as the newer app wrote them.
//   N3: r opens it: read-only, with a request to update. Nothing r types
//   lands, is stored or is pushed.
//   N2: a note of this version that r edits offline while the newer app
//   converts it. r takes the conversion whole and keeps its edit as a
//   conflict copy of its own version.
import { DatabaseSync } from 'node:sqlite';
import * as Y from 'yjs';
import { append, createFolder, createNote, moveNote } from '../helpers/data.js';
import { say } from '../helpers/log.js';
import { scenario } from '../helpers/scenario.js';
import { step } from '../helpers/sync.js';
import { openNote, reload, typeAtEnd, waitInPage } from '../helpers/ui.js';
import { findDb, type Device } from '../lab.js';

/** One paragraph per line, in a layout this app's editor does not use. */
function newerState(lines: string[]) {
  const doc = new Y.Doc();
  const blocks = doc.getMap('blocks');
  const root = doc.getArray<string>('root');
  doc.transact(() => {
    lines.forEach((line, i) => {
      const block = new Y.Map();
      blocks.set(`blk-${i}`, block);
      block.set('kind', 'paragraph');
      block.set('text', new Y.Text(line));
      root.push([`blk-${i}`]);
    });
  });
  return Y.encodeStateAsUpdate(doc);
}

/** Write the row as the newer app would, as a change for w to push. Not
 *  through the app, which refuses it. */
function writeAsNewer(d: Device, id: string, lines: string[]) {
  const db = new DatabaseSync(findDb(d.profileDir)!);
  // The search index's triggers call it (`search::install`).
  db.function('nfc', (text) => String(text).normalize('NFC'));
  db.prepare(
    `UPDATE notes SET yrs_state = ?, body = ?, payload_schema = 3, rev = rev + 1
      WHERE id = ?`
  ).run(newerState(lines), lines.join('\n\n'), id);
  db.close();
}

interface Content {
  title: string;
  body: string;
  state: Uint8Array | null;
  version: number | null;
  parent: string | null;
}
const contentOf = (d: Device, id: string) =>
  d.query<Content>(
    `SELECT title, body, yrs_state AS state, payload_schema AS version,
            parent_collection_id AS parent FROM notes WHERE id = ?`,
    id
  )[0];
const same = (a: Uint8Array | null, b: Uint8Array | null) =>
  Buffer.from(a ?? []).equals(Buffer.from(b ?? []));

await scenario(
  { devices: { w: 'owner', r: 'owner' } },
  async ({ d: { w, r }, problems }) => {
    const n1 = await createNote(w, 'SL Newer', null);
    const n3 = await createNote(w, 'SL Newer open', null);
    const n2 = await createNote(w, 'SL Convert', null);
    await append(w, n2, 'CLASSIC-LINE');
    const target = await createFolder(w, 'SL Target');
    writeAsNewer(w, n1, ['NEWER-ONE', 'NEWER-TWO']);
    writeAsNewer(w, n3, ['OPEN-ONE', 'OPEN-TWO']);
    await step(w);
    await step(r);
    const pulled1 = contentOf(r, n1);
    if (pulled1.version !== 3)
      problems.push(`r: N1 pulled as version ${pulled1.version}`);

    // N1: rename and move, unopened.
    await r.invoke('save_note', {
      input: { id: n1, title: 'SL Newer renamed' }
    });
    await moveNote(r, n1, target);
    await step(r);
    await step(w);
    const moved = contentOf(w, n1);
    if (moved.title !== 'SL Newer renamed' || moved.parent !== target) {
      problems.push(`w: N1 is ${moved.title} in ${moved.parent}`);
    }
    if (
      !same(moved.state, pulled1.state) ||
      moved.body !== pulled1.body ||
      moved.version !== 3
    ) {
      problems.push('w: N1 content or version changed by the rename and move');
    }

    // N3: open and type.
    await reload(r);
    const opened = contentOf(r, n3);
    await openNote(r, n3);
    await waitInPage(r, 'N3 did not show in the editor', () =>
      Boolean(
        document
          .querySelector('.ProseMirror')
          ?.textContent?.includes('OPEN-ONE')
      )
    );
    // Read-only, with the request to update: typing does not land.
    await waitInPage(
      r,
      'N3 opened without the update notice or editable',
      () =>
        document.body.innerText.includes(
          'A newer version of Mindstream made this note'
        ) &&
        document
          .querySelector('.ProseMirror')
          ?.getAttribute('contenteditable') === 'false'
    );
    await typeAtEnd(r, ' TYPED-ON-READER');
    const shown = await r.client.execute(
      () => document.querySelector('.ProseMirror')?.textContent ?? ''
    );
    if (shown.includes('TYPED-ON-READER'))
      problems.push('r: typing landed in N3');
    const typed = contentOf(r, n3);
    say(
      `r: N3 after typing: ${JSON.stringify(typed.body)}, version ${typed.version}`
    );
    if (!same(typed.state, opened.state) || typed.body !== opened.body) {
      problems.push(`r: typing changed N3 to ${JSON.stringify(typed.body)}`);
    }
    await step(r);
    await step(w);

    // N2: an offline edit here meets the conversion.
    await openNote(r, n2);
    await waitInPage(r, 'N2 did not show in the editor', () =>
      Boolean(
        document
          .querySelector('.ProseMirror')
          ?.textContent?.includes('CLASSIC-LINE')
      )
    );
    await typeAtEnd(r, ' OFFLINE-EDIT');
    await r.client.waitUntil(
      async () => contentOf(r, n2).body.includes('OFFLINE-EDIT'),
      {
        timeout: 20_000,
        timeoutMsg: 'r did not save its offline edit'
      }
    );
    // N2 stays open in the editor while the conversion arrives.
    await step(w);
    writeAsNewer(w, n2, ['CONVERTED-LINE']);
    await step(w);
    // Typed just before the pull: still waiting for its autosave, or stored
    // as an unsent edit by then. Either way it is kept.
    await typeAtEnd(r, ' PENDING-EDIT');
    say(`r pulls the conversion: ${JSON.stringify(await step(r))}`);
    const converted = contentOf(r, n2);
    if (converted.version !== 3 || converted.body !== 'CONVERTED-LINE') {
      problems.push(
        `r: N2 is ${JSON.stringify(converted.body)} at version ${converted.version}`
      );
    }
    // The open editor left the document and shows the conversion read-only.
    await waitInPage(
      r,
      'the open N2 did not turn read-only',
      () =>
        document.body.innerText.includes(
          'A newer version of Mindstream made this note'
        ) &&
        document
          .querySelector('.ProseMirror')
          ?.getAttribute('contenteditable') === 'false' &&
        Boolean(
          document
            .querySelector('.ProseMirror')
            ?.textContent?.includes('CONVERTED-LINE')
        )
    );
    // As many copies as edits the pull and the refused save each kept, all of
    // this app's version, the last word in one of them. The refused save's
    // copy is written after the editor turned read-only.
    const copiesOf = () =>
      r.query<{ id: string; version: number | null; body: string }>(
        "SELECT id, payload_schema AS version, body FROM notes WHERE title LIKE 'SL Convert (conflict,%'"
      );
    await r.client.waitUntil(
      async () => copiesOf().some((c) => c.body.includes('PENDING-EDIT')),
      { timeout: 20_000, timeoutMsg: 'r: no copy holds PENDING-EDIT' }
    );
    const copies = copiesOf();
    say(`r: copies of N2 ${JSON.stringify(copies)}`);
    if (
      !copies.length ||
      copies.some((c) => c.version !== null) ||
      !copies.some((c) => c.body.includes('PENDING-EDIT'))
    ) {
      problems.push(`r: conflict copies of N2 ${JSON.stringify(copies)}`);
    }
    await step(r);
    await step(w);

    return {
      notes: [
        {
          title: 'SL Newer renamed',
          id: n1,
          at: '/SL Target',
          marks: ['NEWER-ONE']
        },
        {
          title: 'SL Newer open',
          id: n3,
          at: '/',
          marks: ['OPEN-ONE'],
          absent: ['TYPED-ON-READER']
        },
        {
          title: 'SL Convert',
          id: n2,
          at: '/',
          marks: ['CONVERTED-LINE'],
          absent: ['OFFLINE-EDIT']
        },
        // The pending edit's copy, from the refused save, and the pull's
        // copy of the stored edit, which share a title. When the autosave
        // beat the pull, the pull's copy holds both.
        ...copies.map((c) => ({
          title: 'SL Convert',
          id: c.id,
          copy: true,
          at: '/',
          marks: c.body.includes('PENDING-EDIT')
            ? ['OFFLINE-EDIT', 'PENDING-EDIT']
            : ['OFFLINE-EDIT']
        }))
      ],
      folders: [{ name: 'SL Target', at: '/SL Target' }]
    };
  }
);
