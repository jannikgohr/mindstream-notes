import { cleanup, render } from '@testing-library/svelte';
import { flushSync } from 'svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import SchemaCalendar from './SchemaCalendar.svelte';

// happy-dom's parsed comments fail `instanceof Comment`, so Svelte does not
// skip the anchor that opens a fragment and renders the wrong nodes.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

const calendar = (selected: string, month = selected.slice(0, 7)) => ({
  pluginId: 'p',
  node: {
    type: 'calendar' as const,
    month,
    selected,
    days: {},
    onSelect: 'select',
    onMonth: 'month'
  },
  onEvent: () => {}
});
const day = (attribute: string) =>
  [...document.querySelectorAll(`[data-bits-day][${attribute}]`)].map((cell) =>
    cell.getAttribute('data-value')
  );

beforeEach(() => {
  vi.useFakeTimers({ now: new Date(2026, 11, 22, 23, 59, 30) });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

it('marks the new day as today once midnight passes', () => {
  render(SchemaCalendar, calendar('2026-12-22'));
  expect(day('data-today')).toEqual(['2026-12-22']);
  vi.advanceTimersByTime(60_000);
  flushSync();
  expect(day('data-today')).toEqual(['2026-12-23']);
  vi.advanceTimersByTime(24 * 60 * 60 * 1000);
  flushSync();
  expect(day('data-today')).toEqual(['2026-12-24']);
});

it('marks the new day within a minute of waking from a night asleep', () => {
  render(SchemaCalendar, calendar('2026-12-22'));
  vi.setSystemTime(new Date(2026, 11, 23, 8));
  vi.advanceTimersByTime(60_000);
  flushSync();
  expect(day('data-today')).toEqual(['2026-12-23']);
});

it('takes Tab to the selected day, or to the first of a month without it', async () => {
  const view = render(SchemaCalendar, calendar('2026-12-22'));
  flushSync();
  expect(day('tabindex="0"')).toEqual(['2026-12-22']);
  await view.rerender(calendar('2026-12-09'));
  flushSync();
  expect(day('tabindex="0"')).toEqual(['2026-12-09']);
  await view.rerender(calendar('2026-12-09', '2027-01'));
  flushSync();
  expect(day('tabindex="0"')).toEqual(['2027-01-01']);
  await view.rerender(calendar('2026-12-09'));
  flushSync();
  expect(day('tabindex="0"')).toEqual(['2026-12-09']);
});
