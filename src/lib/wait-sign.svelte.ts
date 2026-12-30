import { untrack } from 'svelte';

/** A wait shorter than this shows nothing. */
export const SIGN_AFTER_MS = 500;
/** A sign that came up stays at least this long, so that it never blinks. */
export const SIGN_STAY_MS = 200;

/**
 * When to show that something loads. Call it while a component is set up.
 * `shown` can outlast `waiting`, so what replaces the sign has to wait for
 * both:
 *
 *     {#if loading || sign.shown}
 *       {#if sign.shown}<p>Loading…</p>{/if}
 *     {:else}
 */
export function waitSign(
  waiting: () => boolean,
  after: () => number = () => SIGN_AFTER_MS
): { readonly shown: boolean } {
  let shown = $state(false);
  let since = 0;
  const on = $derived(waiting());
  $effect(() => {
    const next = on;
    if (next === untrack(() => shown)) return;
    const change = () => {
      shown = next;
      since = performance.now();
    };
    const wait = next
      ? untrack(after)
      : since + SIGN_STAY_MS - performance.now();
    if (wait <= 0) return change();
    const timer = setTimeout(change, wait);
    return () => clearTimeout(timer);
  });
  return {
    get shown() {
      return shown;
    }
  };
}
