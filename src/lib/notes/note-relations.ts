import {
  listNoteLinks,
  loadNote,
  type Note,
  type NoteLinks,
  type NoteLinksAround,
  type NoteSummary
} from '$lib/api';
import { parseNoteHref } from '$lib/editor/plugins/wikilink-href';

export interface NoteRelations {
  outgoing: string[];
  backlinks: string[];
}

type NoteLoader = (id: string) => Promise<Pick<Note, 'body'>>;
type LinkLister = (around?: NoteLinksAround) => Promise<NoteLinks[]>;

// Past this many notes to read, one read of every note's links is cheaper
// than loading each body.
const BULK_READ_AFTER = 20;
let pendingBulkLoad: Promise<void> | null = null;

const linkCache = new Map<string, { modified: string; targetIds: string[] }>();
const pendingLinkLoads = new Map<string, Promise<string[]>>();

/** Extract stable internal note IDs from serialized Markdown links. */
export function noteLinkIds(markdown: string): string[] {
  const ids = new Set<string>();
  for (const match of markdown.matchAll(
    /\]\((mindstream:\/\/note\/[^\s)]+)\)/g
  )) {
    const id = parseNoteHref(match[1]);
    if (id) ids.add(id);
  }
  return [...ids];
}

function canContainNoteLinks(kind: string): boolean {
  return kind === 'markdown';
}

async function linksForNote(
  summary: NoteSummary,
  loader: NoteLoader
): Promise<string[]> {
  const cached = linkCache.get(summary.id);
  if (cached?.modified === summary.modified) return cached.targetIds;
  const pendingKey = `${summary.id}:${summary.modified}`;
  const pending = pendingLinkLoads.get(pendingKey);
  if (pending) return pending;
  const load = loader(summary.id)
    .then((note) => {
      const targetIds = noteLinkIds(note.body ?? '');
      linkCache.set(summary.id, { modified: summary.modified, targetIds });
      return targetIds;
    })
    .catch(() => [])
    .finally(() => pendingLinkLoads.delete(pendingKey));
  pendingLinkLoads.set(pendingKey, load);
  return load;
}

function bulkLoad(lister: LinkLister): Promise<void> {
  pendingBulkLoad ??= lister()
    .then((all) => {
      for (const { id, modified, targets } of all)
        linkCache.set(id, { modified, targetIds: targets });
    })
    .catch((error) => console.warn('[links] bulk read failed', error))
    .finally(() => (pendingBulkLoad = null));
  return pendingBulkLoad;
}

/** Every live note's links to other live notes, by source note ID. */
export async function loadNoteLinks(
  summaries: NoteSummary[],
  loader: NoteLoader = loadNote,
  lister: LinkLister = listNoteLinks
): Promise<Map<string, string[]>> {
  const liveNotes = summaries.filter((note) => !note.trashed);
  const knownIds = new Set(liveNotes.map((note) => note.id));
  const candidates = liveNotes.filter((note) =>
    canContainNoteLinks(note.note_kind)
  );
  const stale = (note: NoteSummary) =>
    linkCache.get(note.id)?.modified !== note.modified;
  if (candidates.filter(stale).length > BULK_READ_AFTER) await bulkLoad(lister);
  // Whatever the bulk read missed, or changed since, loads one by one.
  await Promise.all(
    candidates.filter(stale).map((note) => linksForNote(note, loader))
  );
  return new Map(
    candidates.map((note) => [
      note.id,
      (linkCache.get(note.id)?.targetIds ?? []).filter((id) => knownIds.has(id))
    ])
  );
}

/** Outgoing links and backlinks of one note, among live notes. */
export async function loadNoteRelations(
  noteId: string,
  summaries: NoteSummary[],
  lister: LinkLister = listNoteLinks
): Promise<NoteRelations> {
  const live = new Set(
    summaries.filter((note) => !note.trashed).map((note) => note.id)
  );
  const links = await lister({ of: [noteId], linkingTo: [noteId] });
  return {
    outgoing: (links.find((note) => note.id === noteId)?.targets ?? []).filter(
      (id) => live.has(id)
    ),
    backlinks: links
      .filter(
        (note) =>
          note.id !== noteId &&
          live.has(note.id) &&
          note.targets.includes(noteId)
      )
      .map((note) => note.id)
  };
}

/**
 * The links a graph needs to draw what lies within `depth` links of
 * `focus`, read for those notes alone instead of the whole vault: each
 * step reads the links of the notes it reached and of the notes linking to
 * them. `nodes` are the graph's nodes and `links` its other links, a note's
 * to its tags say, which a step can follow too.
 */
export async function loadLinksAround(
  focus: string,
  depth: number,
  nodes: string[],
  links: [string, string][],
  summaries: NoteSummary[],
  lister: LinkLister = listNoteLinks
): Promise<Map<string, string[]>> {
  const given = new Set(nodes);
  const notes = new Set(
    summaries.filter((note) => !note.trashed).map((note) => note.id)
  );
  const other = new Map<string, string[]>();
  for (const [a, b] of links) {
    (other.get(a) ?? other.set(a, []).get(a)!).push(b);
    (other.get(b) ?? other.set(b, []).get(b)!).push(a);
  }
  const outgoing = new Map<string, string[]>();
  const read = async (of: string[], linkingTo: string[]) => {
    if (!of.length && !linkingTo.length) return;
    for (const { id, targets } of await lister({ of, linkingTo }))
      outgoing.set(id, targets);
  };
  const unread = (ids: Iterable<string>) =>
    [...ids].filter((id) => notes.has(id) && !outgoing.has(id));

  const shown = new Set([focus]);
  let frontier = [focus];
  for (let step = 0; step < depth && frontier.length; step++) {
    const asked = frontier.filter((id) => notes.has(id));
    await read(unread(asked), asked);
    const next: string[] = [];
    const reach = (id: string) => {
      if (!given.has(id) || shown.has(id)) return;
      shown.add(id);
      next.push(id);
    };
    for (const id of frontier) {
      for (const target of outgoing.get(id) ?? []) reach(target);
      for (const linked of other.get(id) ?? []) reach(linked);
    }
    const reached = new Set(frontier);
    for (const [source, targets] of outgoing)
      if (targets.some((target) => reached.has(target))) reach(source);
    frontier = next;
  }
  // The links between the notes reached last.
  await read(unread(shown), []);
  return outgoing;
}

export function clearNoteRelationsCache(): void {
  linkCache.clear();
  pendingBulkLoad = null;
  pendingLinkLoads.clear();
}
