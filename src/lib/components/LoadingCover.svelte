<script lang="ts">
  /** What an editor shows in its place while it loads, over the nearest
   *  positioned ancestor. `waitSign` says when. */
  import { LoaderCircle } from '@lucide/svelte';

  let { label }: { label: string } = $props();
</script>

<div
  role="status"
  class="absolute inset-0 z-10 flex items-center justify-center gap-2 bg-background p-6 text-sm text-muted-foreground"
>
  <LoaderCircle class="size-4 motion-safe:animate-spin" aria-hidden="true" />
  {label}
</div>
