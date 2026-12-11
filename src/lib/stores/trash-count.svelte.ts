import { trashCounts } from '$lib/api';
import { tree } from './tree.svelte';

/**
 * How many notes and folders emptying the trash deletes, as the backend
 * counts its purge. Asked again on every tree reload while `active()` holds,
 * and 0 until the first answer. Call while a component initialises.
 */
export function trashPurgeCount(active: () => boolean): {
  readonly count: number;
} {
  let count = $state(0);
  $effect(() => {
    if (!active()) return;
    void tree.tree;
    let current = true;
    trashCounts().then(
      (counts) => {
        if (current) count = counts.notes + counts.folders;
      },
      (err) => console.error('[trash] trash_counts failed', err)
    );
    return () => {
      current = false;
    };
  });
  return {
    get count() {
      return count;
    }
  };
}
