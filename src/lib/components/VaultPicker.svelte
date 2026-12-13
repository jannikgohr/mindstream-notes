<script lang="ts">
  /**
   * Choose a vault to open. Native shows it in its own window when the vault
   * used last cannot be opened; a browser tab shows it in place of the app
   * when its vault is open in another tab or no longer exists.
   */
  import { onMount } from 'svelte';
  import { ModeWatcher, mode } from 'mode-watcher';
  import {
    getThemeAppearance,
    type ThemeAppearance
  } from '$lib/api/theme-presets';
  import { applyThemeAppearance } from '$lib/settings/theme-presets';
  import { applyMode } from '$lib/settings/appearance';
  import { listen, TauriEventName } from '$lib/api/events';
  import {
    getVaultPickerState,
    openPickerVault,
    REASON_DATABASE_NEWER,
    type PickerFailure,
    type PickerVault
  } from '$lib/api/vault-picker';
  import { createProfile } from '$lib/api/profiles';
  import { isTauri } from '$lib/api/core';
  import { setLanguage, tUi } from '$lib/settings/i18n.svelte';
  import VaultTile from '$lib/components/VaultTile.svelte';
  import { toErrorMessage } from '$lib/api/errors';
  import type { BrowserPickerReason } from '$lib/browser/vaults';

  let { reason }: { reason?: BrowserPickerReason } = $props();
  const native = isTauri();

  let vaults = $state<PickerVault[]>([]);
  let failure = $state<PickerFailure>();
  let loading = $state(true);
  let busy = $state(false);
  let error = $state('');
  let name = $state('');
  let appearance = $state<ThemeAppearance | null>(null);

  const newerVault = $derived(
    failure?.reason === REASON_DATABASE_NEWER
      ? vaults.find((entry) => entry.id === failure?.vaultId)
      : undefined
  );
  const message = $derived.by(() => {
    if (reason?.kind === 'missing') return tUi('vault.picker.missing');
    if (newerVault)
      return tUi('vault.picker.newer').replace('{name}', newerVault.name);
    if (reason?.kind !== 'otherTab') return tUi('vault.picker.message');
    const vault = vaults.find((entry) => entry.id === reason.id);
    if (!vault) return '';
    // The other tab may close while this one waits.
    return vault.inOtherTab
      ? tUi('vault.picker.otherTab').replace('{name}', vault.name)
      : tUi('vault.picker.choose');
  });

  async function refreshAppearance() {
    try {
      appearance = await getThemeAppearance();
      applyMode(appearance.mode);
    } catch (cause) {
      error = toErrorMessage(cause);
    }
  }
  $effect(() => {
    if (appearance)
      applyThemeAppearance(
        appearance.preset,
        $mode === 'dark',
        appearance.uiFontSize
      );
  });
  /** `quiet` keeps the tiles while it reads, for a tab polling ownership. */
  async function refresh(quiet = false) {
    if (!quiet) {
      loading = true;
      error = '';
    }
    try {
      const state = await getVaultPickerState();
      // A poll mustn't save over a theme another tab has chosen since.
      if (!quiet) {
        setLanguage(state.languageCode);
        applyMode(state.themeMode);
      }
      vaults = state.vaults;
      failure = state.failure;
    } catch (cause) {
      if (!quiet) error = toErrorMessage(cause);
    } finally {
      loading = false;
    }
  }
  async function open(id: string) {
    if (busy) return;
    busy = true;
    error = '';
    try {
      await openPickerVault(id);
    } catch (cause) {
      await refresh(true);
      // The message above names a failure the worker reported.
      if (failure?.vaultId !== id) error = toErrorMessage(cause);
    } finally {
      busy = false;
    }
  }
  async function create() {
    if (busy || !name.trim()) return;
    busy = true;
    error = '';
    try {
      const vault = await createProfile(name.trim());
      name = '';
      await refresh();
      await openPickerVault(vault.id);
    } catch (cause) {
      error = toErrorMessage(cause);
    } finally {
      busy = false;
    }
  }
  onMount(() => {
    void refresh();
    void refreshAppearance();
    const unlisten = listen(TauriEventName.UiSettingsChanged, () => {
      void refreshAppearance();
    });
    if (native)
      return () => {
        void unlisten.then((dispose) => dispose());
      };
    // Other tabs close, open, create and rename vaults meanwhile.
    document.title = `${tUi('vault.picker.title')} – Mindstream Notes`;
    const quiet = () => {
      if (!busy) void refresh(true);
    };
    const timer = setInterval(quiet, 3000);
    window.addEventListener('focus', quiet);
    window.addEventListener('storage', quiet);
    return () => {
      clearInterval(timer);
      window.removeEventListener('focus', quiet);
      window.removeEventListener('storage', quiet);
      void unlisten.then((dispose) => dispose());
    };
  });
</script>

<ModeWatcher defaultMode="system" />
<!-- Native's window is about as wide as the column and keeps the form at its
     foot; a browser tab centres the column at its content's height. -->
<div
  class="flex min-h-screen flex-col items-center justify-center bg-background p-6 text-foreground"
>
  <div class={['flex w-full max-w-lg flex-col', native && 'flex-1']}>
    <h1 class="text-xl font-semibold">{tUi('vault.picker.title')}</h1>
    <p class="mt-2 text-sm text-muted-foreground">{message}</p>
    {#if failure && !newerVault}
      <p class="mt-1 text-sm text-muted-foreground">{failure.message}</p>
    {/if}
    {#if error}
      <p class="mt-3 text-sm text-destructive" role="alert">{error}</p>
      <button
        type="button"
        class="mt-2 self-start text-sm underline"
        disabled={busy}
        onclick={() => refresh()}>{tUi('vault.windows.retry')}</button
      >
    {/if}
    {#if loading}
      <p class="mt-4 text-sm" role="status">{tUi('vault.windows.checking')}</p>
    {:else}
      <div class="my-4 flex flex-col gap-2">
        {#each vaults as vault (vault.id)}
          <button
            type="button"
            class="flex items-center gap-2.5 rounded-md border border-border p-3 text-left text-sm hover:bg-accent disabled:opacity-50"
            disabled={busy || !vault.available}
            onclick={() => open(vault.id)}
            ><VaultTile
              id={vault.id}
              name={vault.name}
              color={vault.color}
            /><span class="min-w-0 truncate">{vault.name}</span
            >{#if !vault.available}<span class="text-muted-foreground"
                >{tUi('vault.windows.unavailable')}</span
              >{:else if vault.inOtherTab}<span
                class="ml-auto shrink-0 rounded-full bg-success-subtle px-1.5 py-0.5 text-[11px] font-medium leading-none text-success"
                >{tUi('vault.windows.otherTab')}</span
              >{/if}</button
          >
        {/each}
      </div>
      <form
        class="mt-auto flex gap-2"
        onsubmit={(event) => {
          event.preventDefault();
          void create();
        }}
      >
        <input
          class="min-w-0 flex-1 rounded-md border border-input bg-background px-3 py-2 text-sm"
          aria-label={tUi('vault.create.placeholder')}
          placeholder={tUi('vault.create.placeholder')}
          bind:value={name}
          disabled={busy}
        />
        <button
          type="submit"
          class="rounded-md bg-primary px-3 py-2 text-sm text-primary-foreground disabled:opacity-50"
          disabled={busy || !name.trim()}>{tUi('vault.create.button')}</button
        >
      </form>
    {/if}
  </div>
</div>
