// Folders, notes, moves and shares through the app's own commands, and edits
// built the way each editor builds them (argument shapes: src/lib/api/*.ts).
import * as Y from 'yjs';
import type { Device } from '../lab.js';
import { fragmentText, row } from './read.js';
import { online } from './sync.js';

export const TYPST = 'plugin.com.mindstream.typst.document';
export type Access = 'read_only' | 'read_write';

export async function createFolder(
  d: Device,
  name: string,
  parent: string | null = null
) {
  const folder = await d.invoke<{ id: string }>('create_collection', {
    input: { name, parent_collection_id: parent }
  });
  return folder.id;
}

export async function createNote(
  d: Device,
  title: string,
  parent: string | null,
  kind = 'markdown',
  body = ''
) {
  const note = await d.invoke<{ id?: string; summary?: { id: string } }>(
    'create_note',
    { input: { title, body, parent_collection_id: parent, note_kind: kind } }
  );
  return note.id ?? note.summary!.id;
}

/** Markdown notes `prefix k` in `parent`, each with the line `SEED-k`. */
export async function seededNotes<K extends string>(
  d: Device,
  parent: string | null,
  keys: K[]
) {
  const ids = {} as Record<K, string>;
  for (const key of keys) {
    ids[key] = await createNote(d, `SL ${key}`, parent);
    await append(d, ids[key], `SEED-${key}`);
  }
  return ids;
}

export async function rename(d: Device, id: string, title: string) {
  await d.invoke('save_note', { input: { id, title } });
}

export async function moveNote(d: Device, id: string, target: string | null) {
  await d.invoke('move_many', {
    items: [{ kind: 'note', id }],
    targetCollectionId: target
  });
}

export async function moveFolder(d: Device, id: string, target: string | null) {
  await d.invoke('move_many', {
    items: [{ kind: 'folder', id }],
    targetCollectionId: target
  });
}

export async function trash(
  d: Device,
  id: string,
  kind: 'note' | 'folder' = 'note'
) {
  await d.invoke('trash_many', { items: [{ kind, id }] });
}

export async function purge(
  d: Device,
  id: string,
  kind: 'note' | 'folder' = 'note'
) {
  await d.invoke('purge_many', { items: [{ kind, id }] });
}

export async function share(
  owner: Device,
  folder: string,
  username: string,
  access: Access = 'read_write'
) {
  await online(owner, () =>
    owner.invoke('invite_collection', {
      input: { collection_id: folder, username, access_level: access }
    })
  );
}

/** Accept every pending invitation. */
export async function accept(member: Device) {
  return online(member, async () => {
    const shares = await member.invoke<
      Array<{ invitation_id: string; name: string }>
    >('list_incoming_shares');
    if (shares.length === 0) throw new Error(`${member.name}: no invitation`);
    for (const s of shares) {
      await member.invoke('accept_share', {
        invitationId: s.invitation_id,
        trustChangedKey: false
      });
    }
    return shares.map((s) => s.name);
  });
}

export async function stopSharing(owner: Device, folder: string) {
  await online(owner, () =>
    owner.invoke('stop_sharing_collection', { collectionId: folder })
  );
}

export async function removeMember(
  owner: Device,
  folder: string,
  username: string
) {
  await online(owner, () =>
    owner.invoke('remove_collection_member', {
      input: { collection_id: folder, username }
    })
  );
}

// ---- Markdown: the editor saves its ProseMirror fragment ----

function paragraph(text: string) {
  const element = new Y.XmlElement('paragraph');
  element.insert(0, [new Y.XmlText(text)]);
  return element;
}

async function saveFragment(
  d: Device,
  id: string,
  edit: (fragment: Y.XmlFragment) => void
) {
  const note = row(d, id);
  if (!note) throw new Error(`${d.name}: no note ${id}`);
  const doc = new Y.Doc();
  try {
    if (note.yrs_state?.length) Y.applyUpdate(doc, note.yrs_state);
    const fragment = doc.getXmlFragment('prosemirror');
    if (fragment.length === 0) {
      if (fragment.length) fragment.delete(0, fragment.length);
      const paragraphs = note.body.split(/\n\n+/).filter(Boolean);
      fragment.insert(0, paragraphs.map(paragraph));
    }
    edit(fragment);
    await d.invoke('save_note', {
      input: {
        id,
        body: fragmentText(fragment).join('\n\n'),
        yrs_state: Array.from(Y.encodeStateAsUpdate(doc))
      }
    });
  } finally {
    doc.destroy();
  }
}

/** Append `marker` as a new paragraph. */
export async function append(d: Device, id: string, marker: string) {
  await saveFragment(d, id, (fragment) =>
    fragment.insert(fragment.length, [paragraph(marker)])
  );
}

/** A real 4x4 PNG of one colour, encoded by the device's WebView. */
async function png(d: Device, color: string) {
  return d.client.execute((fill: string) => {
    const canvas = document.createElement('canvas');
    canvas.width = 4;
    canvas.height = 4;
    const context = canvas.getContext('2d')!;
    context.fillStyle = fill;
    context.fillRect(0, 0, 4, 4);
    const data = canvas.toDataURL('image/png').split(',')[1];
    return Array.from(atob(data), (c) => c.charCodeAt(0));
  }, color);
}

export async function uploadImage(d: Device, noteId: string, color: string) {
  const asset = await d.invoke<{ id: string }>('upload_drawing_asset', {
    input: {
      owning_note_id: noteId,
      mime_type: 'image/png',
      bytes: await png(d, color)
    }
  });
  return asset.id;
}

/** Upload an image and append it as an image block, then `marker`. */
export async function appendImage(
  d: Device,
  id: string,
  color: string,
  marker: string
) {
  const asset = await uploadImage(d, id, color);
  await showImage(d, id, asset, marker);
  return asset;
}

/** Append the image `asset` the note's space has, then `marker`. */
export async function showImage(
  d: Device,
  id: string,
  asset: string,
  marker: string
) {
  await saveFragment(d, id, (fragment) => {
    const block = new Y.XmlElement('image-block');
    block.setAttribute('src', `asset:mindstream/${asset}`);
    fragment.insert(fragment.length, [block, paragraph(marker)]);
  });
}

// ---- Other kinds ----

function docOf(d: Device, id: string) {
  const doc = new Y.Doc();
  const state = row(d, id)?.yrs_state;
  if (state?.length) Y.applyUpdate(doc, state);
  return doc;
}

async function saveDoc(d: Device, id: string, doc: Y.Doc, body?: string) {
  const input: Record<string, unknown> = {
    id,
    yrs_state: Array.from(Y.encodeStateAsUpdate(doc))
  };
  if (body !== undefined) input.body = body;
  await d.invoke('save_note', { input });
  doc.destroy();
}

function yMap(fields: Record<string, unknown>) {
  const map = new Y.Map<unknown>();
  for (const [key, value] of Object.entries(fields)) map.set(key, value);
  return map;
}

/** Kanban: cards are Y.Maps in `kanban:cards`; the body lists their labels. */
export async function addCard(d: Device, id: string, label: string) {
  const doc = docOf(d, id);
  doc.transact(() => {
    const columns = doc.getArray<Y.Map<unknown>>('kanban:columns');
    if (columns.length === 0) {
      columns.push(
        [
          { id: 'todo', label: 'To Do' },
          { id: 'doing', label: 'In Progress' },
          { id: 'done', label: 'Done' }
        ].map((c, order) => yMap({ ...c, order }))
      );
    }
    doc
      .getArray<Y.Map<unknown>>('kanban:cards')
      .push([yMap({ id: label, label, column: 'todo', order: Date.now() })]);
  });
  const labels = doc
    .getArray<Y.Map<unknown>>('kanban:cards')
    .toArray()
    .map((card) => String(card.get('label')))
    .sort();
  await saveDoc(d, id, doc, labels.join('\n'));
}

/** Drawing: an image element `elementId` showing a new image. */
export async function drawImage(
  d: Device,
  id: string,
  elementId: string,
  color: string
) {
  const asset = await uploadImage(d, id, color);
  const doc = docOf(d, id);
  const fileId = `file-${elementId}`;
  doc.transact(() => {
    doc.getMap('excalidraw:files').set(fileId, {
      assetId: asset,
      mimeType: 'image/png',
      created: Date.now()
    });
    doc.getMap('excalidraw:elements').set(elementId, {
      id: elementId,
      type: 'image',
      fileId,
      x: 10,
      y: 10,
      width: 50,
      height: 50,
      version: 1,
      isDeleted: false
    });
  });
  await saveDoc(d, id, doc);
  return asset;
}

/** Drawing: a web embed `elementId` of `link`, in view when it opens. */
export async function drawEmbed(
  d: Device,
  id: string,
  elementId: string,
  link: string
) {
  const doc = docOf(d, id);
  doc.getMap('excalidraw:elements').set(elementId, {
    id: elementId,
    type: 'embeddable',
    link,
    x: 100,
    y: 100,
    width: 300,
    height: 200,
    version: 1,
    isDeleted: false
  });
  await saveDoc(d, id, doc);
}

/** Typst (a plugin document): its editor saves the body alone. */
export async function typstAppend(d: Device, id: string, line: string) {
  await d.invoke('save_note', {
    input: { id, body: `${row(d, id)!.body}${line}\n` }
  });
}

function minimalPdf(label: string) {
  const content = `BT /F1 12 Tf 40 250 Td (${label}) Tj ET`;
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>',
    `<< /Length ${content.length} >>\nstream\n${content}\nendstream`,
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>'
  ];
  let pdf = '%PDF-1.4\n';
  const offsets: number[] = [];
  objects.forEach((object, i) => {
    offsets.push(pdf.length);
    pdf += `${i + 1} 0 obj\n${object}\nendobj\n`;
  });
  const xref = pdf.length;
  pdf +=
    `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n` +
    offsets.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('') +
    `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return Array.from(Buffer.from(pdf, 'latin1'));
}

export async function importPdf(
  d: Device,
  title: string,
  parent: string | null
) {
  const note = await d.invoke<{ id?: string; summary?: { id: string } }>(
    'import_pdf_note',
    {
      input: { title, parent_collection_id: parent, bytes: minimalPdf(title) }
    }
  );
  return note.id ?? note.summary!.id;
}

/** PDF: a comment annotation, a whole object under `pdf_annotations`. */
export async function annotate(d: Device, id: string, text: string) {
  const doc = docOf(d, id);
  const now = new Date().toISOString();
  doc.getMap('pdf_annotations').set(text, {
    id: text,
    type: 'comment',
    pageIndex: 0,
    rects: [{ x: 72, y: 200, width: 120, height: 14 }],
    color: '#ffd400',
    opacity: 1,
    authorId: d.name,
    createdAt: now,
    updatedAt: now,
    body: text
  });
  await saveDoc(d, id, doc);
}
