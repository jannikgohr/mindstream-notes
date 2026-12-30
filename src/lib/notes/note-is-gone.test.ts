import { afterEach, expect, it } from 'vitest';
import { tree } from '$lib/stores/tree.svelte';
import { pullProgress } from '$lib/sync/pull-progress.svelte';
import { noteIsGone } from './note-is-gone';

afterEach(() => pullProgress.running(false));

it('counts no note as gone before a load has worked', () => {
  pullProgress.running(true);
  pullProgress.completed(false);
  pullProgress.running(false);
  // As after a load that failed.
  tree.ready = true;
  expect(noteIsGone('note')).toBe(false);
  tree.notesById = {};
  expect(noteIsGone('note')).toBe(true);
});

it('waits for a sync that went through, not for one that failed', () => {
  tree.notesById = {};
  pullProgress.running(true);
  expect(noteIsGone('note')).toBe(false);
  pullProgress.running(false);
  expect(noteIsGone('note')).toBe(false);
  pullProgress.running(true);
  pullProgress.completed(true);
  expect(noteIsGone('note')).toBe(false);
  pullProgress.running(false);
  expect(noteIsGone('note')).toBe(true);
});

it('waits for the next sync in a window opened while one runs', () => {
  tree.notesById = {};
  // Says which copy replaced the note, to another listener after this one.
  pullProgress.completed(true);
  expect(noteIsGone('note')).toBe(false);
  pullProgress.running(false);
  expect(noteIsGone('note')).toBe(false);
  pullProgress.running(true);
  pullProgress.completed(true);
  pullProgress.running(false);
  expect(noteIsGone('note')).toBe(true);
});

it.each([
  ['before', true],
  ['after', false]
])(
  'waits when the second of two syncs fails that started %s the first went through',
  (_, before) => {
    tree.notesById = {};
    pullProgress.running(true);
    if (before) pullProgress.running(true);
    pullProgress.completed(true);
    if (!before) pullProgress.running(true);
    expect(noteIsGone('note')).toBe(false);
    // One end for both. The second may have made a copy it did not name.
    pullProgress.running(false);
    expect(noteIsGone('note')).toBe(false);
  }
);

it('counts two overlapping syncs once both went through', () => {
  tree.notesById = {};
  pullProgress.running(true);
  pullProgress.running(true);
  pullProgress.completed(true);
  expect(noteIsGone('note')).toBe(false);
  pullProgress.completed(true);
  pullProgress.running(false);
  expect(noteIsGone('note')).toBe(true);
});
