import type { Link } from './server.js';

export const TREE_SHOWN = 'mindstream:tree-shown';
export type VaultKind = 'empty' | 'small' | 'wiki';
export interface Sample {
  start: 'first visit' | 'first launch' | 'cold' | 'warm';
  /** Navigation start → the tree's first frame. */
  ms: number;
  /** Native: asking the driver to launch the app → the tree's first frame. */
  totalMs?: number;
  /** Web: what the server sent until then. */
  sentKiB?: number;
}
export interface Options {
  runs: number;
  cache: string;
  link: Link;
  h2: boolean;
  headed: boolean;
  dropCaches: boolean;
}
