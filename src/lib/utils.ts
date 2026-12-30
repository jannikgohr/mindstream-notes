import { clsx, type ClassValue } from 'clsx';
import { twMerge } from 'tailwind-merge';

/** shadcn-svelte's standard className helper. */
export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}

const SHORT_NAME_LENGTH = 50;

/** A name for the middle of a sentence, where a long one would bury the rest:
 *  cut to about two lines of a dialog or a toast. */
export function shortName(name: string): string {
  const characters = Array.from(name);
  return characters.length > SHORT_NAME_LENGTH
    ? `${characters.slice(0, SHORT_NAME_LENGTH).join('').trimEnd()}…`
    : name;
}

// Same order as `a.localeCompare(b, undefined, { sensitivity: 'base' })`,
// which builds a collator on every call: slow over a vault's worth of names.
const labelCollator = new Intl.Collator(undefined, { sensitivity: 'base' });

/** Case- and accent-insensitive order for names, titles and tags. */
export const compareLabels = labelCollator.compare;
