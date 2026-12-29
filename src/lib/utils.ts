import { clsx, type ClassValue } from 'clsx';
import { twMerge } from 'tailwind-merge';

/** shadcn-svelte's standard className helper. */
export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}

// Same order as `a.localeCompare(b, undefined, { sensitivity: 'base' })`,
// which builds a collator on every call: slow over a vault's worth of names.
const labelCollator = new Intl.Collator(undefined, { sensitivity: 'base' });

/** Case- and accent-insensitive order for names, titles and tags. */
export const compareLabels = labelCollator.compare;
