<script lang="ts">
  /**
   * What the vault menu shows beside a hovered or focused row: the vault's
   * full name, the account it syncs with and how many notes it has.
   */
  import {
    autoUpdate,
    computePosition,
    flip,
    offset,
    shift
  } from '@floating-ui/dom';
  import VaultTile from '$lib/components/VaultTile.svelte';
  import VaultDetails from '$lib/components/VaultDetails.svelte';
  import type { Profile } from '$lib/api/profiles';
  import type { VaultSummary } from '$lib/api/vault-summary';

  let {
    id,
    anchor,
    profile,
    summary
  }: {
    id: string;
    anchor: HTMLElement;
    profile: Profile;
    summary: VaultSummary | undefined;
  } = $props();

  let card: HTMLDivElement | null = $state(null);

  $effect(() => {
    if (!card) return;
    const el = card;
    const target = anchor;
    return autoUpdate(target, el, () => {
      void computePosition(target, el, {
        strategy: 'fixed',
        placement: 'right-start',
        middleware: [offset(10), flip(), shift({ padding: 6 })]
      }).then(({ x, y }) => {
        el.style.left = `${x}px`;
        el.style.top = `${y}px`;
        // Hidden until placed, so it never flashes in the corner.
        el.style.visibility = 'visible';
      });
    });
  });
</script>

<div
  bind:this={card}
  {id}
  role="tooltip"
  class="pointer-events-none invisible fixed left-0 top-0 z-350 w-64 space-y-2 rounded-md border border-border bg-popover p-3 text-xs text-popover-foreground shadow-lg"
>
  <div class="flex items-start gap-2">
    <VaultTile id={profile.id} name={profile.name} color={profile.color} />
    <p class="min-w-0 text-sm font-medium [overflow-wrap:anywhere]">
      {profile.name}
    </p>
  </div>
  <VaultDetails {summary} />
</div>
