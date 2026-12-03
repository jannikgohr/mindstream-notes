import { describe, expect, it } from 'vitest';
import type { NoteSummary } from '$lib/api';
import {
  EMPTY_NOTE_SEARCH_FILTERS,
  recentNotes,
  suggestFilterValues,
  tagFilterOptions
} from './filters';

const now = Date.parse('2026-12-03T12:00:00Z');
const daysAgo = (d: number) => new Date(now - d * 86_400_000).toISOString();

const note = (
  id: string,
  over: Partial<NoteSummary> & { age: number }
): NoteSummary =>
  ({
    id,
    note_kind: 'markdown',
    tags: [],
    favourite: false,
    trashed: false,
    modified: daysAgo(over.age),
    ...over
  }) as NoteSummary;

const notes = [
  note('old-pdf', { age: 40, note_kind: 'pdf' }),
  note('fresh', { age: 0.5, tags: ['work/urgent'] }),
  note('week-board', { age: 5, note_kind: 'kanban', favourite: true }),
  note('binned', { age: 0.1, trashed: true }),
  note('month', { age: 20, tags: ['home'] })
];
const ids = (list: NoteSummary[]) => list.map((n) => n.id);

describe('recentNotes', () => {
  it('lists live notes newest first, up to the limit', () => {
    expect(ids(recentNotes(notes, EMPTY_NOTE_SEARCH_FILTERS, now, 3))).toEqual([
      'fresh',
      'week-board',
      'month'
    ]);
  });

  it('keeps notes of any selected kind', () => {
    const f = { ...EMPTY_NOTE_SEARCH_FILTERS, kinds: ['pdf', 'kanban'] };
    expect(ids(recentNotes(notes, f, now, 10))).toEqual([
      'week-board',
      'old-pdf'
    ]);
  });

  it('combines filters', () => {
    const f = {
      ...EMPTY_NOTE_SEARCH_FILTERS,
      editedWithin: 'week' as const,
      favouritesOnly: true
    };
    expect(ids(recentNotes(notes, f, now, 10))).toEqual(['week-board']);
  });

  it('bounds the edit window', () => {
    const within = (editedWithin: 'day' | 'week' | 'month') =>
      ids(
        recentNotes(
          notes,
          { ...EMPTY_NOTE_SEARCH_FILTERS, editedWithin },
          now,
          10
        )
      );
    expect(within('day')).toEqual(['fresh']);
    expect(within('week')).toEqual(['fresh', 'week-board']);
    expect(within('month')).toEqual(['fresh', 'week-board', 'month']);
  });

  it('matches a parent tag', () => {
    const f = { ...EMPTY_NOTE_SEARCH_FILTERS, tags: ['work'] };
    expect(ids(recentNotes(notes, f, now, 10))).toEqual(['fresh']);
  });
});

describe('tag suggestions', () => {
  const tagged = [
    note('a', { age: 1, tags: ['work/meetings', 'work/reading'] }),
    note('b', { age: 1, tags: ['work/meetings', 'homework'] }),
    note('c', { age: 1, tags: ['garden'] }),
    note('d', { age: 1, tags: ['garden'], trashed: true })
  ];
  const options = tagFilterOptions(tagged);

  it('counts each note once per tag or parent tag, most used first', () => {
    expect(options.map((o) => [o.value, o.count])).toEqual([
      ['work', 2],
      ['work/meetings', 2],
      ['garden', 1],
      ['homework', 1],
      ['work/reading', 1]
    ]);
  });

  it('counts tags named like object keys', () => {
    const odd = tagFilterOptions([
      note('o', { age: 1, tags: ['constructor', '__proto__'] })
    ]);
    expect(odd.map((o) => [o.value, o.count])).toEqual([
      ['__proto__', 1],
      ['constructor', 1]
    ]);
  });

  it('puts prefix matches first and leaves out selected tags', () => {
    const values = (typed: string, selected: string[] = []) =>
      suggestFilterValues(options, typed, selected, 10).map((o) => o.value);
    expect(values('work')).toEqual([
      'work',
      'work/meetings',
      'work/reading',
      'homework'
    ]);
    expect(values('', ['work'])).toEqual([
      'work/meetings',
      'garden',
      'homework',
      'work/reading'
    ]);
  });

  it('ranks a match after a slash above one mid-word', () => {
    const ranked = suggestFilterValues(
      tagFilterOptions([
        note('x', { age: 1, tags: ['bread', 'bread/rye'] }),
        note('y', { age: 1, tags: ['bread'] }),
        note('z', { age: 1, tags: ['work/reading'] })
      ]),
      'read',
      [],
      10
    );
    expect(ranked.map((o) => o.value)).toEqual([
      'work/reading',
      'bread',
      'bread/rye'
    ]);
  });
});
