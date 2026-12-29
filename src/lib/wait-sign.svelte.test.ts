import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import { SIGN_AFTER_MS, SIGN_STAY_MS, waitSign } from './wait-sign.svelte';

let waiting = $state(0);
let sign: { readonly shown: boolean };
let stop: () => void;

/** A number says why it waits. Zero is not to wait. */
function set(next: boolean | number) {
  waiting = Number(next);
  flushSync();
}

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'performance']
  });
  waiting = 0;
  stop = $effect.root(() => {
    sign = waitSign(() => waiting > 0);
  });
  flushSync();
});
afterEach(() => {
  stop();
  vi.useRealTimers();
});

it('says nothing about a short wait', () => {
  set(true);
  vi.advanceTimersByTime(SIGN_AFTER_MS - 1);
  set(false);
  vi.advanceTimersByTime(SIGN_AFTER_MS);
  expect(sign.shown).toBe(false);
});

it('stays long enough to be read when the wait ends right after it came', () => {
  set(true);
  vi.advanceTimersByTime(SIGN_AFTER_MS + 10);
  expect(sign.shown).toBe(true);
  set(false);
  expect(sign.shown).toBe(true);
  vi.advanceTimersByTime(SIGN_STAY_MS - 10);
  expect(sign.shown).toBe(false);
});

it('goes at once after a long wait', () => {
  set(true);
  vi.advanceTimersByTime(SIGN_AFTER_MS + SIGN_STAY_MS);
  set(false);
  expect(sign.shown).toBe(false);
});

it('stays up when the next wait starts while it lingers', () => {
  set(true);
  vi.advanceTimersByTime(SIGN_AFTER_MS + 10);
  set(false);
  set(true);
  vi.advanceTimersByTime(SIGN_STAY_MS * 2);
  expect(sign.shown).toBe(true);
});

it('counts from the start of the wait when only the reason changes', () => {
  set(1);
  vi.advanceTimersByTime(SIGN_AFTER_MS - 100);
  set(2);
  vi.advanceTimersByTime(100);
  expect(sign.shown).toBe(true);
});
