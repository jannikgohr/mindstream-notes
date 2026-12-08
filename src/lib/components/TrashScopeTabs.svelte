<script lang="ts">
  import { tooltip } from '$lib/actions/tooltip';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { isBrowserDemo } from '$lib/browser/demo';
  import {
    setTrashScope,
    trashView,
    type TrashScope
  } from '$lib/stores/note-source.svelte';

  let { class: className = '' }: { class?: string } = $props();

  const scopes: {
    id: TrashScope;
    labelKey: 'trash.scope.vault' | 'trash.scope.shared';
    hintKey: 'trash.scope.vault.hint' | 'trash.scope.shared.hint';
  }[] = [
    {
      id: 'vault',
      labelKey: 'trash.scope.vault',
      hintKey: 'trash.scope.vault.hint'
    },
    {
      id: 'shared',
      labelKey: 'trash.scope.shared',
      hintKey: 'trash.scope.shared.hint'
    }
  ];
</script>

{#if !isBrowserDemo()}
  <div
    class="flex min-w-0 items-center gap-0.5 {className}"
    role="group"
    aria-label={tUi('trash.scope.label')}
  >
    {#each scopes as scope (scope.id)}
      <button
        type="button"
        aria-pressed={trashView.scope === scope.id}
        class="min-w-0 flex-1 truncate whitespace-nowrap rounded-md px-1.5 py-1 font-medium transition-colors {trashView.scope ===
        scope.id
          ? 'bg-accent-brand/10 text-accent-brand'
          : 'text-muted-foreground hover:bg-accent hover:text-foreground'}"
        use:tooltip={tUi(scope.hintKey)}
        onclick={() => setTrashScope(scope.id)}
      >
        {tUi(scope.labelKey)}
      </button>
    {/each}
  </div>
{/if}
