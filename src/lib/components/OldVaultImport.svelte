<!--
  Holds the app back on the first start of 0.5 on a vault from 0.4 while its
  notes are imported, then says what came over, for this vault and for every
  other vault the app imported at start. Remove after 0.5.x.
-->
<script lang="ts">
  import { onMount, type Snippet } from 'svelte';
  import { isMobile } from '$lib/platform';
  import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  import WindowControls from '$lib/components/WindowControls.svelte';
  import {
    initWindowChrome,
    windowChrome
  } from '$lib/window/decorations.svelte';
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

  const failures = $derived(
    results.filter(({ outcome }) => outcome.status !== 'imported').length +
      (unexpected ? 1 : 0)
  );
  const title = $derived(
    failures === 0
      ? 'oldVault.imported.title'
      : failures < results.length + (unexpected ? 1 : 0)
        ? 'oldVault.partial.title'
        : 'oldVault.failed.title'
  );

  onMount(() => {
    if (!isMobile()) initWindowChrome();
    void run();
  });

  // Windows hands out canonical paths in the verbatim form, \\?\C:\….
  function shownPath(path: string): string {
    if (path.startsWith('\\\\?\\UNC\\')) return `\\\\${path.slice(8)}`;
    return path.startsWith('\\\\?\\') ? path.slice(4) : path;
  }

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

{#snippet bar()}
  <header data-tauri-drag-region>
    <span class="brand" data-tauri-drag-region>mindstream.</span>
    {#if !isMobile() && windowChrome.customDecorations}
      <span class="controls"><WindowControls /></span>
    {/if}
  </header>
{/snippet}

{#if phase === 'done'}
  {@render children()}
{:else if phase === 'importing'}
  <div class="old-vault">
    {@render bar()}
    <div class="body" role="status" aria-live="polite" aria-busy="true">
      <div class="spinner" aria-hidden="true"></div>
      <h1>{tUi('oldVault.importing.title')}</h1>
      <p>{tUi('oldVault.importing.message')}</p>
    </div>
  </div>
{:else if phase === 'result'}
  <div class="old-vault">
    {@render bar()}
    <div class="body" role="alert">
      <h1>{tUi(title)}</h1>
      <ul class="vaults">
        {#if unexpected}
          <li>
            <details>
              <summary>
                <span class="status failed">
                  {tUi('oldVault.failed.retry.short')}
                </span>
              </summary>
              <p>{tUi('oldVault.failed.retry')}</p>
              <p class="detail">{unexpected}</p>
            </details>
          </li>
        {/if}
        {#each results as { vault, outcome }, index (index)}
          <li>
            <details
              open={outcome.status === 'imported' &&
                outcome.sharedFolders.length > 0}
            >
              <summary>
                {#if vault}<span class="vault">{vault}</span>{/if}
                {#if outcome.status === 'imported'}
                  <span class="status">
                    {tUiFormat('oldVault.imported.counts', {
                      notes: outcome.notes,
                      folders: outcome.folders,
                      attachments: outcome.attachments
                    })}
                  </span>
                {:else if outcome.status === 'tooOld'}
                  <span class="status failed">
                    {tUi('oldVault.tooOld.short')}
                  </span>
                {:else}
                  <span class="status failed">
                    {tUi(
                      outcome.retry
                        ? 'oldVault.failed.retry.short'
                        : 'oldVault.failed.gone.short'
                    )}
                  </span>
                {/if}
              </summary>
              {#if outcome.status === 'imported'}
                {#if outcome.sharedFolders.length > 0}
                  <p>{tUi('oldVault.imported.shared')}</p>
                  <ul class="shared">
                    {#each outcome.sharedFolders as name, folder (folder)}
                      <li>{name}</li>
                    {/each}
                  </ul>
                {/if}
                <p>{tUi('oldVault.kept')}</p>
              {:else if outcome.status === 'tooOld'}
                <p>{tUi('oldVault.tooOld.message')}</p>
                <p>{tUi('oldVault.untouched')}</p>
              {:else}
                <p>
                  {tUi(
                    outcome.retry
                      ? 'oldVault.failed.retry'
                      : 'oldVault.failed.gone'
                  )}
                </p>
                <p class="detail">{outcome.message}</p>
                <p>{tUi('oldVault.untouched')}</p>
              {/if}
              <p class="detail">{shownPath(outcome.source)}</p>
            </details>
          </li>
        {/each}
      </ul>
      <!-- svelte-ignore a11y_autofocus -->
      <button autofocus onclick={close}>
        {tUi('oldVault.continue')}
      </button>
    </div>
  </div>
{/if}

<style>
  .old-vault {
    display: flex;
    flex-direction: column;
    height: 100vh;
    color: var(--color-foreground, oklch(0.985 0 0));
    background: var(--color-background, oklch(0.185 0.003 286.2));
  }
  header {
    flex-shrink: 0;
    display: flex;
    align-items: center;
    gap: 0.5rem;
    min-height: 2.5rem;
    padding: env(safe-area-inset-top) 0.5rem 0 0.75rem;
    border-bottom: 1px solid var(--color-border, oklch(0.285 0.004 286.2));
  }
  .brand {
    flex: 1;
    align-self: stretch;
    display: flex;
    align-items: center;
    font-size: 0.875rem;
    font-weight: 600;
  }
  .controls {
    display: flex;
    align-items: center;
  }
  .body {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: safe center;
    gap: 0.75rem;
    overflow-y: auto;
    padding: 2rem 1rem;
    box-sizing: border-box;
    text-align: center;
  }
  h1 {
    font-size: 1.125rem;
    font-weight: 600;
  }
  p {
    max-width: 36rem;
    font-size: 0.875rem;
  }
  .vaults {
    width: 100%;
    max-width: 36rem;
    border: 1px solid var(--color-border, oklch(0.285 0.004 286.2));
    border-radius: 0.5rem;
    text-align: left;
    font-size: 0.875rem;
  }
  .vaults > li + li {
    border-top: 1px solid var(--color-border, oklch(0.285 0.004 286.2));
  }
  summary {
    display: flex;
    align-items: baseline;
    gap: 0.75rem;
    padding: 0.5rem 0.75rem;
    cursor: pointer;
    list-style: none;
  }
  summary::-webkit-details-marker {
    display: none;
  }
  summary::after {
    content: '';
    align-self: center;
    flex-shrink: 0;
    width: 0.4rem;
    height: 0.4rem;
    border-right: 1.5px solid currentColor;
    border-bottom: 1.5px solid currentColor;
    opacity: 0.6;
    transform: rotate(-45deg);
  }
  details[open] > summary::after {
    transform: rotate(45deg);
  }
  .vault {
    font-weight: 600;
    overflow-wrap: break-word;
    min-width: 0;
  }
  .status {
    margin-left: auto;
    text-align: right;
    opacity: 0.7;
  }
  .status.failed {
    opacity: 1;
    color: var(--color-destructive, oklch(0.704 0.191 22.216));
  }
  details > p {
    padding: 0 0.75rem 0.5rem;
    opacity: 0.8;
  }
  .shared {
    padding: 0 0.75rem 0.5rem 1.75rem;
    list-style: disc;
    font-weight: 600;
  }
  .detail {
    overflow-wrap: anywhere;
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
