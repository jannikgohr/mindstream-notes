/**
 * In-memory fixtures for unit tests and disposable browser UI builds with
 * VITE_BROWSER_MOCKS=1. Normal browser sessions use the Rust SQLite worker.
 * Seeded once at module load to keep UI fixture content deterministic.
 */

import type {
  Collection,
  CreateCollectionInput,
  UpdateCollectionInput
} from './collections';
import type {
  CreateNoteInput,
  Note,
  NoteLinks,
  NoteLinksAround,
  NoteKind,
  NoteSummary,
  SavedNote,
  UpdateNoteInput
} from './notes';
import type { Asset, AssetSummary, UploadAssetInput } from './assets';
import type { ImportPdfNoteInput, ImportInkPdfNoteInput } from './assets';
import type { SearchFilters, SearchHit } from './search';
import type { IndexedNoteData } from './plugin-note-data';
import type { SaveSignatureInput, SignatureRecord } from './signatures';
import type {
  Version,
  VersionAction,
  VersionOrigin,
  VersionSummary
} from './history';
import { mockSearchNotes } from './search-matcher';
import { matchesSearchFilters } from '$lib/search/filters';
import type { DemoNote } from './onboarding';
import type { NoteContentStats } from './content-stats';
import { extractAssetIds } from '$lib/notes-export/markdown';
import { pdfAssetIdFromBody } from '$lib/pdf/viewer-helpers';
import { serializeYjsSnapshot } from '$lib/history/snapshot';
import {
  countWords,
  markdownToPlain,
  wordTokens
} from '$lib/content-stats/word-count';

const collections: Collection[] = [];
const notes = new Map<string, Note>();
/** Note id to plugin id to key to JSON text: `plugin_data_state`. */
const pluginData = new Map<string, Map<string, Record<string, string>>>();

/** A JSON value `note-data.find` can find: a number or a short string. */
function findable(json: string): boolean {
  const value: unknown = JSON.parse(json);
  return (
    typeof value === 'number' ||
    (typeof value === 'string' && new TextEncoder().encode(value).length <= 255)
  );
}
const assets = new Map<string, Asset>();
/** Derived, local-only extracted text for PDF notes (mirrors notes.pdf_text). */
const pdfTexts = new Map<string, string>();
/** Local, automatic note history (mirrors note_versions). */
interface MockVersion extends Version {
  _seq: number;
}
const noteVersions: MockVersion[] = [];
let versionSeq = 0;

function nowIso(): string {
  return new Date().toISOString();
}

function randId(prefix: 'note' | 'coll' | 'asset' | 'ver'): string {
  return `${prefix}_${crypto.randomUUID?.() ?? Math.random().toString(36).slice(2)}`;
}

function summary(n: Note): NoteSummary {
  // Strip body for list calls.
  const { body: _body, ...s } = n;
  return s;
}

function maxPosition(arr: { position: number }[]): number {
  return arr.reduce((m, x) => Math.max(m, x.position), -1);
}

function collectionIsUnderTrash(id: string | null | undefined): boolean {
  let current = id ?? null;
  const seen = new Set<string>();
  while (current) {
    if (seen.has(current)) return false;
    seen.add(current);
    const collection = collections.find((c) => c.id === current);
    if (collection?.trashed) return true;
    current = collection?.parent_collection_id ?? null;
  }
  return false;
}

/** In the trash, itself or through a folder above it. */
function noteInTrash(note: Note): boolean {
  return note.trashed || collectionIsUnderTrash(note.parent_collection_id);
}

/** Every folder in the trash, itself or through a folder above it. */
function trashedCollectionIds(): Set<string> {
  return new Set(
    collections.filter((c) => collectionIsUnderTrash(c.id)).map((c) => c.id)
  );
}

function stripVersion(v: MockVersion): VersionSummary {
  const { body: _b, _seq: _s, ...summary } = v;
  return summary;
}

/**
 * Approximate word churn between two markdown snapshots (multiset diff over the
 * same plain-word tokens the Rust side counts). Close enough for the browser
 * fallback; the real delta is computed in content_stats.rs.
 */
function versionMagnitude(
  oldMd: string,
  newMd: string
): { added: number; removed: number } {
  const counts = (s: string): Map<string, number> => {
    const m = new Map<string, number>();
    for (const w of wordTokens(markdownToPlain(s))) {
      m.set(w, (m.get(w) ?? 0) + 1);
    }
    return m;
  };
  const a = counts(oldMd);
  const b = counts(newMd);
  let added = 0;
  let removed = 0;
  for (const [w, n] of b) added += Math.max(0, n - (a.get(w) ?? 0));
  for (const [w, n] of a) removed += Math.max(0, n - (b.get(w) ?? 0));
  return { added, removed };
}

/**
 * Approximate non-whitespace character churn (the "tokens" fallback magnitude).
 * Multiset diff over raw-markdown non-whitespace chars; the real delta is a
 * sequence diff in content_stats.rs.
 */
function tokenMagnitude(
  oldMd: string,
  newMd: string
): { added: number; removed: number } {
  const counts = (s: string): Map<string, number> => {
    const m = new Map<string, number>();
    for (const ch of s) {
      if (!/\s/.test(ch)) m.set(ch, (m.get(ch) ?? 0) + 1);
    }
    return m;
  };
  const a = counts(oldMd);
  const b = counts(newMd);
  let added = 0;
  let removed = 0;
  for (const [ch, n] of b) added += Math.max(0, n - (a.get(ch) ?? 0));
  for (const [ch, n] of a) removed += Math.max(0, n - (b.get(ch) ?? 0));
  return { added, removed };
}

(function seed() {
  const t = nowIso();
  const work: Collection = {
    id: 'coll_seed_work',
    parent_collection_id: null,
    name: 'Work',
    position: 0,
    created: t,
    modified: t,
    share_id: null,
    shared_role: null,
    shared_owner: null,
    shared_by_me: false
  };
  const personal: Collection = {
    id: 'coll_seed_personal',
    parent_collection_id: null,
    name: 'Personal',
    position: 1,
    created: t,
    modified: t,
    share_id: null,
    shared_role: null,
    shared_owner: null,
    shared_by_me: false
  };
  collections.push(work, personal);

  const welcome: Note = {
    id: 'note_seed_welcome',
    parent_collection_id: null,
    title: 'Welcome',
    body: '# Welcome\n\nYou are running in browser fallback mode (no Tauri). Open the desktop app for full persistence.\n',
    position: 0,
    created: t,
    modified: t,
    tags: [],
    trashed: false,
    favourite: false,
    pushed: false,
    note_kind: 'markdown',
    yrs_state: []
  };
  const meeting: Note = {
    id: 'note_seed_meeting',
    parent_collection_id: work.id,
    title: 'Sprint planning',
    body: '# Sprint planning\n\n## Agenda\n\n1. Carry-over from last sprint\n2. Capacity check\n3. Commit\n',
    position: 0,
    created: t,
    modified: t,
    tags: [],
    trashed: false,
    favourite: false,
    pushed: false,
    note_kind: 'markdown',
    yrs_state: []
  };
  const ideas: Note = {
    id: 'note_seed_ideas',
    parent_collection_id: personal.id,
    title: 'Ideas',
    body: '# Ideas\n\n- Try a graph view\n- Backlinks panel\n- Daily notes\n',
    position: 0,
    created: t,
    modified: t,
    tags: [],
    trashed: false,
    favourite: false,
    pushed: false,
    note_kind: 'markdown',
    yrs_state: []
  };
  notes.set(welcome.id, welcome);
  notes.set(meeting.id, meeting);
  notes.set(ideas.id, ideas);
})();

export const mockApi = {
  loadTree() {
    return {
      collections: structuredClone(collections),
      notes: [...notes.values()].map(summary)
    };
  },
  // ---- Collections ----
  async listCollections(): Promise<Collection[]> {
    return [...collections];
  },
  async createCollection(input: CreateCollectionInput): Promise<Collection> {
    const t = nowIso();
    const siblings = collections.filter(
      (c) => c.parent_collection_id === (input.parent_collection_id ?? null)
    );
    const c: Collection = {
      id: randId('coll'),
      parent_collection_id: input.parent_collection_id ?? null,
      name: input.name,
      position: maxPosition(siblings) + 1,
      created: t,
      modified: t,
      share_id: null,
      shared_role: null,
      shared_owner: null,
      shared_by_me: false
    };
    collections.push(c);
    return c;
  },
  async updateCollection(input: UpdateCollectionInput): Promise<Collection> {
    const c = collections.find((x) => x.id === input.id);
    if (!c) throw new Error(`collection ${input.id} not found`);
    if (input.name !== undefined) c.name = input.name;
    if (input.parent_collection_id !== undefined)
      c.parent_collection_id = input.parent_collection_id;
    if (input.position !== undefined) c.position = input.position;
    c.modified = nowIso();
    return { ...c };
  },
  async deleteCollection(id: string): Promise<void> {
    const idx = collections.findIndex((c) => c.id === id);
    if (idx === -1) throw new Error(`collection ${id} not found`);
    collections.splice(idx, 1);
    for (const c of [...collections]) {
      if (c.parent_collection_id === id) {
        await this.deleteCollection(c.id);
      }
    }
    for (const [noteId, n] of [...notes]) {
      if (n.parent_collection_id === id) notes.delete(noteId);
    }
  },
  async trashCollection(id: string): Promise<void> {
    const c = collections.find((x) => x.id === id);
    if (!c) throw new Error(`collection ${id} not found`);
    c.trashed = true;
    c.modified = nowIso();
  },
  async restoreCollection(id: string): Promise<void> {
    const c = collections.find((x) => x.id === id);
    if (!c) throw new Error(`collection ${id} not found`);
    c.trashed = false;
    if (collectionIsUnderTrash(c.parent_collection_id)) {
      c.parent_collection_id = null;
    }
    c.modified = nowIso();
  },

  // ---- Notes ----
  async insertDemoNote(input: DemoNote): Promise<Note> {
    const created = await this.createNote(input);
    notes.delete(created.id);
    const note = {
      ...created,
      id: input.id,
      yrs_state: input.yrsState
    };
    notes.set(note.id, note);
    return { ...note };
  },
  async listNotes(includeTrashed: boolean): Promise<NoteSummary[]> {
    const arr = [...notes.values()].filter(
      (n) => includeTrashed || !noteInTrash(n)
    );
    return arr.map(summary);
  },
  async listNoteLinks(around?: NoteLinksAround): Promise<NoteLinks[]> {
    const all = [...notes.values()]
      .filter((n) => !noteInTrash(n) && n.note_kind === 'markdown')
      .map((n) => ({
        id: n.id,
        modified: n.modified,
        targets: [
          ...new Set(
            [...n.body.matchAll(/\]\(mindstream:\/\/note\/([^\s)]+)\)/g)].map(
              (m) => decodeURIComponent(m[1])
            )
          )
        ]
      }));
    if (!around) return all;
    return all.filter(
      (n) =>
        around.of.includes(n.id) ||
        n.targets.some((id) => around.linkingTo.includes(id))
    );
  },
  async loadNote(id: string): Promise<Note> {
    const n = notes.get(id);
    if (!n) throw new Error(`note ${id} not found`);
    return { ...n };
  },
  async createNote(
    input: CreateNoteInput,
    sourceNoteId?: string
  ): Promise<Note> {
    const t = nowIso();
    const source = sourceNoteId ? notes.get(sourceNoteId) : undefined;
    // As `notes::create_from`: these kinds keep their content in the document.
    const document =
      source?.note_kind === input.note_kind &&
      ['kanban', 'freeform', 'ink', 'pdf'].includes(source?.note_kind ?? '')
        ? source
        : undefined;
    const siblings = [...notes.values()].filter(
      (n) => n.parent_collection_id === (input.parent_collection_id ?? null)
    );
    const n: Note = {
      id: randId('note'),
      parent_collection_id: input.parent_collection_id ?? null,
      title: input.title ?? 'Untitled',
      body: document?.body ?? input.body ?? '',
      position: maxPosition(siblings) + 1,
      created: t,
      modified: t,
      tags: [...(input.tags ?? [])],
      trashed: false,
      favourite: false,
      pushed: false,
      note_kind: input.note_kind ?? 'markdown',
      yrs_state: [...(document?.yrs_state ?? [])]
    };
    notes.set(n.id, n);
    if (input.plugin_data)
      pluginData.set(
        n.id,
        new Map([
          [input.plugin_data.plugin_id, { ...input.plugin_data.entries }]
        ])
      );
    return { ...n };
  },
  /** `plugin_data::index`, without the shares a mock vault cannot have. */
  async noteDataIndex(pluginId: string): Promise<IndexedNoteData[]> {
    const rows: IndexedNoteData[] = [];
    for (const [noteId, plugins] of pluginData) {
      const note = notes.get(noteId);
      if (!note || noteInTrash(note)) continue;
      for (const [key, json] of Object.entries(plugins.get(pluginId) ?? {}))
        if (findable(json)) rows.push({ noteId, key, json });
    }
    return rows.sort(
      (a, b) =>
        a.key.localeCompare(b.key) ||
        a.json.localeCompare(b.json) ||
        a.noteId.localeCompare(b.noteId)
    );
  },
  /** `plugin_data::lookup`: the oldest live note with that value. */
  async noteDataLookup(
    pluginId: string,
    key: string,
    json: string
  ): Promise<string | null> {
    if (!findable(json))
      throw new Error(
        'a value to match must be a JSON number or a string of at most 255 bytes'
      );
    const found = [...pluginData]
      .filter(([noteId, plugins]) => {
        const note = notes.get(noteId);
        return (
          note && !noteInTrash(note) && plugins.get(pluginId)?.[key] === json
        );
      })
      .map(([noteId]) => notes.get(noteId)!)
      .sort(
        (a, b) => a.created.localeCompare(b.created) || a.id.localeCompare(b.id)
      );
    return found[0]?.id ?? null;
  },
  async saveNote(input: UpdateNoteInput): Promise<SavedNote> {
    const n = notes.get(input.id);
    if (!n) throw new Error(`note ${input.id} not found`);
    if (
      n.note_kind === 'markdown' &&
      n.yrs_state.length > 0 &&
      input.body !== undefined &&
      input.yrs_state === undefined
    )
      throw new Error(`note ${input.id}: a Markdown body needs its state`);
    if (input.title !== undefined) n.title = input.title;
    if (input.body !== undefined) n.body = input.body;
    if (input.parent_collection_id !== undefined) {
      n.parent_collection_id = input.parent_collection_id;
    }
    if (input.position !== undefined) n.position = input.position;
    if (input.tags !== undefined) n.tags = [...input.tags];
    if (input.yrs_state !== undefined) {
      if (n.note_kind === 'ink') {
        const { InkDocument } = await import('$lib/ink/document');
        const { backgroundSignature } =
          await import('$lib/ink/pdf-backgrounds');
        const before = InkDocument.fromBytes(n.yrs_state),
          after = InkDocument.fromBytes(input.yrs_state);
        try {
          const { readRecognizedText } = await import('$lib/ink/page-document');
          if (
            backgroundSignature(
              before.pages(),
              readRecognizedText(before.doc)
            ) !==
            backgroundSignature(after.pages(), readRecognizedText(after.doc))
          )
            pdfTexts.delete(n.id);
        } finally {
          before.doc.destroy();
          after.doc.destroy();
        }
      }
      n.yrs_state = [...input.yrs_state];
    }
    n.modified = nowIso();
    const { yrs_state, ...saved } = n;
    return input.yrs_state === undefined ? { ...saved, yrs_state } : saved;
  },
  async trashNote(id: string): Promise<void> {
    const n = notes.get(id);
    if (!n) throw new Error(`note ${id} not found`);
    n.trashed = true;
    n.modified = nowIso();
  },
  async restoreNote(id: string): Promise<void> {
    const n = notes.get(id);
    if (!n) throw new Error(`note ${id} not found`);
    n.trashed = false;
    if (collectionIsUnderTrash(n.parent_collection_id)) {
      n.parent_collection_id = null;
    }
    n.modified = nowIso();
  },
  async setNoteFavourite(id: string, favourite: boolean): Promise<void> {
    const n = notes.get(id);
    if (!n) throw new Error(`note ${id} not found`);
    n.favourite = favourite;
  },
  async purgeNote(id: string): Promise<void> {
    if (!notes.delete(id)) throw new Error(`note ${id} not found`);
    // Mimic the Rust ON DELETE CASCADE — clean up any assets owned by
    // the purged note so dev-mode fallback matches Tauri behaviour.
    for (const [aid, a] of assets) {
      if (a.owning_note_id === id) assets.delete(aid);
    }
  },

  async searchNotes(
    query: string,
    filters?: SearchFilters
  ): Promise<SearchHit[]> {
    const pool = [...notes.values()]
      .filter(
        (n) => !noteInTrash(n) && (!filters || matchesSearchFilters(n, filters))
      )
      .map((n) => ({
        ...n,
        // For PDF notes the body is just a JSON asset pointer; the searchable
        // text lives in the derived pdf_text index (mirrors the Rust side).
        body:
          n.note_kind === 'pdf' || n.note_kind === 'ink'
            ? (pdfTexts.get(n.id) ?? '')
            : n.body,
        tags: n.tags
      }));
    const hits = mockSearchNotes(pool, query);
    // Drop body from each emitted note summary so the shape matches
    // Rust's NoteSummary (no body).
    return hits.map((h) => {
      const summary = { ...(h.note as unknown as Note) };
      const { body: _b, yrs_state: _y, ...rest } = summary;
      return { ...h, note: rest as unknown as SearchHit['note'] };
    });
  },

  // ---- Drawing assets ----
  async uploadDrawingAsset(input: UploadAssetInput): Promise<AssetSummary> {
    const bytes = new Uint8Array(await input.file.arrayBuffer());
    if (!notes.has(input.owning_note_id)) {
      throw new Error(`note ${input.owning_note_id} not found`);
    }
    const t = nowIso();
    const a: Asset = {
      id: randId('asset'),
      owning_note_id: input.owning_note_id,
      mime_type: input.mime_type,
      size: input.file.size,
      created: t,
      modified: t,
      pushed: false,
      bytes
    };
    assets.set(a.id, a);
    const { bytes: _bytes, ...summary } = a;
    return summary;
  },
  // One space here: every note sees every attachment.
  async fetchDrawingAsset(_noteId: string, id: string): Promise<Asset> {
    const a = assets.get(id);
    if (!a) throw new Error(`asset ${id} not found`);
    return { ...a, bytes: a.bytes.slice() };
  },
  async bringInsertedAssets(): Promise<boolean> {
    return false;
  },
  async importPdfNote(input: ImportPdfNoteInput): Promise<Note> {
    const note = await this.createNote({
      title: input.title,
      parent_collection_id: input.parent_collection_id,
      note_kind: 'pdf',
      tags: input.tags
    });
    const asset = await this.uploadDrawingAsset({
      owning_note_id: note.id,
      mime_type: 'application/pdf',
      file: input.file
    });
    note.body = JSON.stringify({ pdfAssetId: asset.id });
    notes.set(note.id, note);
    return { ...note };
  },
  async importInkPdfNote(input: ImportInkPdfNoteInput): Promise<Note> {
    if (!input.bytes.length && !assets.has(input.asset_id))
      throw new Error(`asset ${input.asset_id} not found`);
    const note = await mockApi.createNote({
      title: input.title,
      parent_collection_id: input.parent_collection_id,
      note_kind: 'ink'
    });
    const asset: Asset = {
      id: input.asset_id,
      owning_note_id: note.id,
      mime_type: 'application/pdf',
      bytes: new Uint8Array(input.bytes),
      size: input.bytes.length,
      created: nowIso(),
      modified: nowIso(),
      pushed: false
    };
    if (input.bytes.length) assets.set(asset.id, asset);
    note.yrs_state = input.yrs_state;
    notes.set(note.id, note);
    return { ...note };
  },
  async setPdfText(
    noteId: string,
    text: string,
    expectedSignature?: string
  ): Promise<void> {
    const n = notes.get(noteId);
    // Idempotent + PDF-only, mirroring the Rust `pdf_text IS NULL` guard.
    if (n?.note_kind === 'ink' && expectedSignature !== undefined) {
      const { InkDocument } = await import('$lib/ink/document');
      const { backgroundSignature } = await import('$lib/ink/pdf-backgrounds');
      const doc = InkDocument.fromBytes(n.yrs_state);
      try {
        const { readRecognizedText } = await import('$lib/ink/page-document');
        if (
          backgroundSignature(doc.pages(), readRecognizedText(doc.doc)) ===
          expectedSignature
        )
          pdfTexts.set(noteId, text);
      } finally {
        doc.doc.destroy();
      }
    } else if (n?.note_kind === 'pdf' && !pdfTexts.has(noteId)) {
      pdfTexts.set(noteId, text);
    }
  },
  async pdfNotesMissingText(): Promise<string[]> {
    return [...notes.values()]
      .filter(
        (n) =>
          (n.note_kind === 'pdf' || n.note_kind === 'ink') &&
          !noteInTrash(n) &&
          !pdfTexts.has(n.id)
      )
      .map((n) => n.id);
  },
  async pdfNoteNeedsText(noteId: string): Promise<boolean> {
    const n = notes.get(noteId);
    return (
      (n?.note_kind === 'pdf' || n?.note_kind === 'ink') &&
      !pdfTexts.has(noteId)
    );
  },

  // ---- Content stats ----
  async noteContentStats(noteId: string): Promise<NoteContentStats> {
    const n = notes.get(noteId);
    if (!n) return { words: 0, attachments: 0 };
    const words =
      n.note_kind === 'pdf' || n.note_kind === 'ink'
        ? countWords(pdfTexts.get(noteId) ?? '')
        : countWords(markdownToPlain(n.body));
    const attachments = new Set(extractAssetIds(n.body));
    const pdf = pdfAssetIdFromBody(n.body);
    if (pdf) attachments.add(pdf);
    return { words, attachments: attachments.size };
  },

  // ---- Note history ----
  async captureNoteVersion(
    noteId: string,
    noteKind: NoteKind,
    action: VersionAction,
    markdown: string,
    refVersionId: string | null,
    origin: VersionOrigin = 'local'
  ): Promise<VersionSummary | null> {
    const forNote = noteVersions
      .filter((v) => v.note_id === noteId)
      .sort((a, b) => b._seq - a._seq);
    const latest = forNote[0];
    // Dedup: unchanged content never creates a version.
    if (latest && latest.body === markdown) return null;
    // First snapshot is the note's creation point.
    const effAction: VersionAction = latest ? action : 'created';
    const prev = latest?.body ?? '';
    const magnitude =
      noteKind === 'markdown'
        ? versionMagnitude(prev, markdown)
        : { added: 0, removed: 0 };
    const tok =
      noteKind === 'markdown'
        ? tokenMagnitude(prev, markdown)
        : {
            added: Math.max(0, markdown.length - prev.length),
            removed: Math.max(0, prev.length - markdown.length)
          };
    const ref_created =
      effAction === 'reverted' && refVersionId
        ? (noteVersions.find((v) => v.id === refVersionId)?.created ?? null)
        : null;
    const v: MockVersion = {
      id: randId('ver'),
      note_id: noteId,
      created: nowIso(),
      note_kind: noteKind,
      action: effAction,
      label: null,
      ref_version_id: refVersionId,
      ref_created,
      words_added: magnitude.added,
      words_removed: magnitude.removed,
      tokens_added: tok.added,
      tokens_removed: tok.removed,
      size: markdown.length,
      origin,
      body: markdown,
      _seq: versionSeq++
    };
    noteVersions.push(v);
    // Safety cap: keep the newest 200 for this note.
    const kept = new Set(
      noteVersions
        .filter((x) => x.note_id === noteId)
        .sort((a, b) => b._seq - a._seq)
        .slice(0, 200)
        .map((x) => x.id)
    );
    for (let i = noteVersions.length - 1; i >= 0; i--) {
      const x = noteVersions[i];
      if (x.note_id === noteId && !kept.has(x.id)) noteVersions.splice(i, 1);
    }
    return stripVersion(v);
  },
  async captureCurrentNoteVersion(
    noteId: string,
    action: VersionAction,
    refVersionId: string | null,
    origin: VersionOrigin = 'local'
  ): Promise<VersionSummary | null> {
    const note = notes.get(noteId);
    if (!note) throw new Error(`note ${noteId} not found`);
    const snapshot =
      note.note_kind === 'markdown'
        ? note.body
        : serializeYjsSnapshot(note.note_kind, note.yrs_state);
    return this.captureNoteVersion(
      noteId,
      note.note_kind,
      action,
      snapshot,
      refVersionId,
      origin
    );
  },
  async listNoteVersions(noteId: string): Promise<VersionSummary[]> {
    return noteVersions
      .filter((v) => v.note_id === noteId)
      .sort((a, b) => b._seq - a._seq)
      .map(stripVersion);
  },
  async loadNoteVersion(versionId: string): Promise<Version> {
    const v = noteVersions.find((x) => x.id === versionId);
    if (!v) throw new Error(`note version ${versionId} not found`);
    const { _seq: _s, ...rest } = v;
    return { ...rest };
  },
  async pruneNoteVersions(retentionDays: number | null): Promise<number> {
    if (retentionDays === null) return 0;
    const cutoff = new Date(
      Date.now() - retentionDays * 24 * 60 * 60 * 1000
    ).toISOString();
    let removed = 0;
    for (let i = noteVersions.length - 1; i >= 0; i--) {
      if (noteVersions[i].created < cutoff) {
        noteVersions.splice(i, 1);
        removed++;
      }
    }
    return removed;
  },
  async trashCounts() {
    const folderIds = trashedCollectionIds();
    const noteCount = [...notes.values()].filter(noteInTrash).length;
    return { notes: noteCount, folders: folderIds.size };
  },
  async emptyTrash() {
    const counts = await this.trashCounts();
    const folderIds = trashedCollectionIds();
    for (const [id, note] of [...notes]) {
      if (noteInTrash(note)) await this.purgeNote(id);
    }
    for (let i = collections.length - 1; i >= 0; i--) {
      const id = collections[i].id;
      if (folderIds.has(id)) collections.splice(i, 1);
    }
    return counts;
  },
  async listSignatures(): Promise<SignatureRecord[]> {
    return loadMockSignatures();
  },
  async saveSignature(input: SaveSignatureInput): Promise<SignatureRecord> {
    const list = loadMockSignatures();
    const t = nowIso();
    const existing = list.find((s) => s.id === input.id);
    let rec: SignatureRecord;
    if (existing) {
      existing.data = input.data;
      existing.modified = t;
      rec = existing;
    } else {
      rec = {
        id: input.id,
        data: input.data,
        created: t,
        modified: t,
        pushed: false
      };
      list.push(rec);
    }
    saveMockSignatures(list);
    return { ...rec };
  },
  async deleteSignature(id: string): Promise<void> {
    saveMockSignatures(loadMockSignatures().filter((s) => s.id !== id));
  }
};

// Dev signatures persist in localStorage so the picker survives a reload,
// standing in for the synced SQLite table the Tauri build uses.
const MOCK_SIGNATURES_KEY = 'mindstream.mock.signatures.v1';
function loadMockSignatures(): SignatureRecord[] {
  if (typeof localStorage === 'undefined') return [];
  try {
    const raw = localStorage.getItem(MOCK_SIGNATURES_KEY);
    const parsed = raw ? (JSON.parse(raw) as SignatureRecord[]) : [];
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}
function saveMockSignatures(list: SignatureRecord[]): void {
  if (typeof localStorage === 'undefined') return;
  try {
    localStorage.setItem(MOCK_SIGNATURES_KEY, JSON.stringify(list));
  } catch {
    /* ignore quota / serialisation errors in the dev fallback */
  }
}
