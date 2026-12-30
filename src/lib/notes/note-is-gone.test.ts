import { expect, it } from 'vitest';
import { tree } from '$lib/stores/tree.svelte';
import { pullProgress } from '$lib/sync/pull-progress.svelte';
import { noteIsGone } from './note-is-gone';

it('counts no note as gone before a load has worked', () => {
  pullProgress.completed(false);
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
  pullProgress.running(false);
  expect(noteIsGone('note')).toBe(true);
});

it('does not count a sync that brought notes after another went through', () => {
  tree.notesById = {};
  // In the browser two syncs can overlap, with one start and one end.
  pullProgress.running(true);
  pullProgress.completed(true);
  pullProgress.brought();
  pullProgress.running(false);
  expect(noteIsGone('note')).toBe(false);
});
