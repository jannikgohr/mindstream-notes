import { afterEach, describe, expect, it } from 'vitest';
import { splitAvailable } from './split-available.svelte';

/** Set the emulated viewport width and fire the resize the module listens for. */
function resizeTo(width: number) {
  // happy-dom's innerWidth is a plain settable property.
  (window as unknown as { innerWidth: number }).innerWidth = width;
  window.dispatchEvent(new Event('resize'));
}

describe('splitAvailable', () => {
  const original = window.innerWidth;
  afterEach(() => resizeTo(original));

  it('tracks a live resize across the threshold', () => {
    resizeTo(1280);
    expect(splitAvailable()).toBe(true);
    resizeTo(500);
    expect(splitAvailable()).toBe(false);
    resizeTo(1024);
    expect(splitAvailable()).toBe(true);
  });
});
