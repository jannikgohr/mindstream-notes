/**
 * Which steps of a kept undo history are left after a change made elsewhere.
 *
 * Losing a step is fine, touching what somebody else wrote is not. Text gives
 * no certain answer to what became of a word, so this looks at whole units
 * only, which are lines or top-level blocks. A step goes when it is about a
 * unit that changed, or about one that reads like one that did.
 */

import { type Hunk } from '$lib/notes/remote-change';

/** Units `start` to `end` of a text, and what came in their place. */
export interface UnitChange {
  start: number;
  end: number;
  /** The units as strings, empty when blank. */
  removed: string[];
  added: string[];
}

export function unitChanges(base: string[], found: Hunk[]): UnitChange[] {
  return found.map(({ start, end, lines }) => ({
    start,
    end,
    removed: base.slice(start, end),
    added: lines
  }));
}

/** The change without the units it leaves alone at either end. */
function trimmed({ start, removed, added }: UnitChange) {
  const shorter = Math.min(removed.length, added.length);
  let head = 0;
  while (head < shorter && removed[head] === added[head]) head++;
  let tail = 0;
  while (tail < shorter - head && removed.at(-1 - tail) === added.at(-1 - tail))
    tail++;
  return { start: start + head, end: start + removed.length - tail };
}

const onlyBlanks = ({ removed, added }: UnitChange) =>
  removed.filter(Boolean).join() === added.filter(Boolean).join();

/**
 * How many of `steps` can run. Each one is a list of changes, one after the
 * other. The first that meets a change made elsewhere ends the count, because
 * the ones past it would follow from the wrong text.
 */
export function stepsLeft(
  elsewhere: UnitChange[],
  steps: Iterable<UnitChange[]>
): number {
  const written = new Set(
    elsewhere.flatMap(({ removed, added }) => [...removed, ...added])
  );
  // Blank units are everywhere. They only count for a step about nothing else.
  const blanksToo = written.delete('');
  let places = elsewhere.map(({ start, end }) => ({ start, end }));
  let left = 0;
  for (const step of steps) {
    for (const own of step) {
      if ([...own.removed, ...own.added].some((unit) => written.has(unit)))
        return left;
      if (blanksToo && onlyBlanks(own)) return left;
      // Units it only puts in may be there again, in other words.
      const { start, end } = trimmed(own);
      const putsIn = start === end && own.added.length > own.removed.length;
      const meets = places.some(
        (place) =>
          (own.start < place.end && place.start < own.end) ||
          (putsIn && start <= place.end && start >= place.start)
      );
      if (meets) return left;
      const grown = own.added.length - own.removed.length;
      places = places.map((place) =>
        own.end <= place.start
          ? { start: place.start + grown, end: place.end + grown }
          : place
      );
    }
    left++;
  }
  return left;
}
