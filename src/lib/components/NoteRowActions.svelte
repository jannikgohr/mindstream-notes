<script lang="ts">
  /**
   * A note row's favourite and delete buttons. The row is a `group`: the
   * buttons leave the layout until it is hovered or holds keyboard focus (a
   * mouse click does not count), so idle titles use the full row width. A
   * favourite's star stays.
   */
  import { Trash2 } from '@lucide/svelte';
  import { tooltip } from '$lib/actions/tooltip';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { setNoteFavourite, tree } from '$lib/stores/tree.svelte';
  import FavouriteStar from './FavouriteStar.svelte';
  import { trashWithUndo } from './trash-with-undo';

  let {
    id,
    canFavourite,
    canDelete
  }: { id: string; canFavourite: boolean; canDelete: boolean } = $props();

  const fav = $derived(tree.notesById[id]?.favourite === true);
</script>

{#if canFavourite}
  <button
    type="button"
    class="shrink-0 rounded p-1 text-muted-foreground hover:text-foreground {fav
      ? ''
      : 'on-row-focus hidden group-hover:inline-flex'}"
    onclick={() => void setNoteFavourite(id, !fav)}
    use:tooltip={fav ? tUi('favourite.remove') : tUi('favourite.add')}
    aria-pressed={fav}
    aria-label={fav ? tUi('favourite.remove') : tUi('favourite.add')}
  >
    <FavouriteStar size={14} favourited={fav} />
  </button>
{/if}
{#if canDelete}
  <button
    type="button"
    class="on-row-focus hidden shrink-0 rounded p-1 text-muted-foreground hover:text-destructive group-hover:inline-flex"
    onclick={() => void trashWithUndo([{ kind: 'note', id }])}
    use:tooltip={tUi('fileTree.delete')}
    aria-label={tUi('fileTree.delete')}
  >
    <Trash2 size={14} />
  </button>
{/if}

<style>
  /* Not Tailwind's `group-has-*`: its selector ends in `*`, and with that every
   * block added to an open note restyles the whole note. */
  :global(.group:has(:focus-visible)) .on-row-focus {
    display: inline-flex;
  }
</style>
