import { cleanup, render } from '@testing-library/svelte';
import { flushSync } from 'svelte';
import { afterEach, expect, it } from 'vitest';
import { tagFilter, tagsForNewNote } from '$lib/stores/tag-filter.svelte';
import MobileViewOptions from './MobileViewOptions.svelte';

afterEach(() => {
  cleanup();
  tagFilter.tags = [];
});

it('stops tagging new notes while the hidden list keeps the filter', async () => {
  tagFilter.tags = ['work'];
  const view = render(MobileViewOptions, { props: { hidden: false } });
  expect(tagsForNewNote()).toEqual(['work']);

  await view.rerender({ hidden: true });
  flushSync();
  expect(tagsForNewNote()).toEqual([]);
  expect(tagFilter.tags).toEqual(['work']);

  await view.rerender({ hidden: false });
  flushSync();
  expect(tagsForNewNote()).toEqual(['work']);
});
