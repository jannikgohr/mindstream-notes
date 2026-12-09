<!--
  Holds the app back on the first start of 0.5 on a vault from 0.4 while its
  notes are imported, then says what came over, for this vault and for every
  other vault the app imported at start. Remove after 0.5.x.
-->
<script lang="ts">
  import { onMount, type Snippet } from 'svelte';
  import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  import {
    dismissOldVaultResults,
    importOldVault,
    oldVaultPending,
    oldVaultResults,
    type VaultOutcome
  } from '$lib/api/old-vault';

  let { children }: { children: Snippet } = $props();

  let phase = $state<'checking' | 'importing' | 'result' | 'done'>('checking');
  let results = $state<VaultOutcome[]>([]);
  let unexpected = $state<string | null>(null);

  onMount(() => {
    void run();
  });

  async function run(): Promise<void> {
    let pending: boolean;
    try {
      pending = await oldVaultPending();
    } catch (error) {
      // The app reports a vault it cannot open on its own.
      console.error('[old-vault] check failed', error);
      phase = 'done';
      return;
    }
    try {
      // The app imports every vault on the device at start, see
      // src-tauri/src/old_vault.rs.
      results = await oldVaultResults();
    } catch (error) {
      console.error('[old-vault] results unavailable', error);
    }
    if (!pending && results.length === 0) {
      phase = 'done';
      return;
    }
    if (pending) phase = 'importing';
    // A supervised desktop window stays hidden until it reports ready.
    const { loadProfilesAtStartup } =
      await import('$lib/stores/profiles.svelte');
    await loadProfilesAtStartup();
    if (pending) {
      try {
        const outcome = await importOldVault();
        if (outcome) results = [{ vault: null, outcome }, ...results];
        // A write during startup loads the tree from the empty new database
        // before the import runs, and the mobile layout keeps a loaded tree.
        const { tree, loadTree } = await import('$lib/stores/tree.svelte');
        if (tree.ready || tree.loading) await loadTree();
      } catch (error) {
        console.error('[old-vault] import failed', error);
        unexpected = error instanceof Error ? error.message : String(error);
      }
    }
    phase = results.length > 0 || unexpected ? 'result' : 'done';
  }

  function close(): void {
    dismissOldVaultResults().catch((error: unknown) =>
      console.error('[old-vault] dismiss failed', error)
    );
    phase = 'done';
  }
</script>

{#if phase === 'done'}
  {@render children()}
{:else if phase === 'importing'}
  <div class="old-vault" role="status" aria-live="polite" aria-busy="true">
    <div class="spinner" aria-hidden="true"></div>
    <h1>{tUi('oldVault.importing.title')}</h1>
    <p>{tUi('oldVault.importing.message')}</p>
  </div>
{:else if phase === 'result'}
  <div class="old-vault" role="alert">
    {#if unexpected}
      <section>
        <h1>{tUi('oldVault.failed.title')}</h1>
        <p>{tUi('oldVault.failed.retry')}</p>
        <p class="detail">{unexpected}</p>
      </section>
    {/if}
    {#each results as { vault, outcome }, index (index)}
      <section>
        {#if vault}
          <p class="vault">{vault}</p>
        {/if}
        {#if outcome.status === 'imported'}
          <h1>{tUi('oldVault.imported.title')}</h1>
          <p>
            {tUiFormat('oldVault.imported.counts', {
              notes: outcome.notes,
              folders: outcome.folders,
              attachments: outcome.attachments
            })}
          </p>
          {#if outcome.sharedFolders.length > 0}
            <p>{tUi('oldVault.imported.shared')}</p>
            <ul>
              {#each outcome.sharedFolders as name, folder (folder)}
                <li>{name}</li>
              {/each}
            </ul>
          {/if}
          <p class="file">
            {tUiFormat('oldVault.kept', { file: outcome.source })}
          </p>
        {:else if outcome.status === 'tooOld'}
          <h1>{tUi('oldVault.tooOld.title')}</h1>
          <p>{tUi('oldVault.tooOld.message')}</p>
          <p class="file">
            {tUiFormat('oldVault.untouched', { file: outcome.source })}
          </p>
        {:else}
          <h1>{tUi('oldVault.failed.title')}</h1>
          <p>
            {tUi(
              outcome.retry ? 'oldVault.failed.retry' : 'oldVault.failed.gone'
            )}
          </p>
          <p class="file">
            {tUiFormat('oldVault.untouched', { file: outcome.source })}
          </p>
          <p class="detail">{outcome.message}</p>
        {/if}
      </section>
    {/each}
    <!-- svelte-ignore a11y_autofocus -->
    <button autofocus onclick={close}>
      {tUi('oldVault.continue')}
    </button>
  </div>
{/if}

<style>
  .old-vault {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: safe center;
    gap: 0.75rem;
    height: 100vh;
    overflow-y: auto;
    padding: 2rem 1rem;
    box-sizing: border-box;
    text-align: center;
    color: var(--color-foreground, oklch(0.985 0 0));
    background: var(--color-background, oklch(0.185 0.003 286.2));
  }
  section {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.75rem;
  }
  section + section {
    margin-top: 1rem;
  }
  .vault {
    font-weight: 600;
    opacity: 0.7;
  }
  h1 {
    font-size: 1.125rem;
    font-weight: 600;
  }
  p,
  ul {
    max-width: 36rem;
    font-size: 0.875rem;
  }
  ul {
    font-weight: 600;
  }
  .file,
  .detail {
    opacity: 0.7;
    overflow-wrap: anywhere;
  }
  .detail {
    font-family: var(--font-mono, monospace);
    font-size: 0.75rem;
  }
  .spinner {
    width: 1.5rem;
    height: 1.5rem;
    border: 2px solid currentColor;
    border-right-color: transparent;
    border-radius: 9999px;
    animation: spin 0.8s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .spinner {
      animation: none;
    }
  }
  button {
    margin-top: 0.5rem;
    padding: 0.5rem 1.25rem;
    border-radius: 0.375rem;
    border: 1px solid var(--color-border, oklch(0.285 0.004 286.2));
    background: var(--color-accent, oklch(0.245 0.004 286.2));
    color: inherit;
    cursor: pointer;
    font-size: 0.875rem;
  }
</style>
