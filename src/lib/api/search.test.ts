import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { invoke, Channel } = vi.hoisted(() => ({
  invoke: vi.fn(),
  Channel: class {
    constructor(public onmessage: (message: unknown) => void) {}
  }
}));
vi.mock('@tauri-apps/api/core', () => ({
  invoke: (command: string, args?: unknown) => invoke(command, args),
  Channel
}));

import { searchNotes, type SearchFilters } from './search';

const NO_FILTERS: SearchFilters = {
  kinds: [],
  tags: [],
  editedAfter: null,
  favouritesOnly: false
};
const NOTE = {
  id: 'n1',
  parent_collection_id: null,
  title: 'Groceries',
  position: 0,
  created: '2026-01-01T00:00:00Z',
  modified: '2026-01-01T00:00:00Z',
  tags: [],
  trashed: false,
  favourite: false,
  pushed: true,
  note_kind: 'markdown'
};

const HIT = {
  note: NOTE,
  snippet: 'buy milk',
  title_matches: [{ start: 0, end: 3 }],
  snippet_matches: [{ start: 4, end: 8 }]
};

function setTauri(on: boolean): void {
  if (on)
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
  else
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
}

describe('searchNotes — browser fallback', () => {
  it('resolves to an array via the mock store', async () => {
    await expect(searchNotes('anything', NO_FILTERS)).resolves.toBeInstanceOf(
      Array
    );
  });
});

describe('searchNotes — Tauri (parse path)', () => {
  beforeEach(() => {
    setTauri(true);
    invoke.mockReset();
  });
  afterEach(() => setTauri(false));

  type Args = { query: string; onHits: InstanceType<typeof Channel> };

  /** Sends `batches` on the channel, then answers with their hit count. */
  function answer(...batches: unknown[]) {
    invoke.mockImplementation(async (_command: string, args: Args) => {
      for (const batch of batches) args.onHits.onmessage(batch);
      return batches.flat().length;
    });
  }

  it('hands over each batch and resolves with all the hits', async () => {
    const second = { ...HIT, note: { ...NOTE, id: 'n2' } };
    answer([HIT], [second]);
    const batches: string[][] = [];
    const hits = await searchNotes('milk', NO_FILTERS, (batch) =>
      batches.push(batch.map((hit) => hit.note.id))
    );
    expect(batches).toEqual([['n1'], ['n2']]);
    expect(hits.map((hit) => hit.note.id)).toEqual(['n1', 'n2']);
    expect(hits[0].title_matches).toEqual([{ start: 0, end: 3 }]);
    expect(invoke).toHaveBeenCalledWith('search_notes', {
      query: 'milk',
      filters: NO_FILTERS,
      onHits: expect.any(Channel)
    });
  });

  it('waits for batches that arrive after the response', async () => {
    let deliver = () => {};
    invoke.mockImplementation(async (_command: string, args: Args) => {
      deliver = () => args.onHits.onmessage([HIT]);
      return 1;
    });
    let settled = false;
    const pending = searchNotes('milk', NO_FILTERS).then((hits) => {
      settled = true;
      return [...hits];
    });
    // Lets the response through, and everything it would resolve.
    await new Promise((resolve) => setTimeout(resolve));
    expect(settled).toBe(false);
    deliver();
    expect(await pending).toHaveLength(1);
  });

  it('throws when a batch is not an array', async () => {
    invoke.mockImplementation(async (_command: string, args: Args) => {
      args.onHits.onmessage({});
      return 1;
    });
    await expect(searchNotes('x', NO_FILTERS)).rejects.toThrow(
      /search hits must be an array/
    );
  });

  it('throws when a match-range list is not an array', async () => {
    answer([{ ...HIT, title_matches: 'nope' }]);
    await expect(searchNotes('x', NO_FILTERS)).rejects.toThrow(
      /title_matches must be an array/
    );
  });

  it('throws when a match range is missing an endpoint', async () => {
    answer([{ ...HIT, snippet_matches: [{ start: 1 }] }]);
    await expect(searchNotes('x', NO_FILTERS)).rejects.toThrow(
      /match range.end/
    );
  });
});
