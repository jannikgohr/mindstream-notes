<script lang="ts">
  /**
   * Choose a vault to open. Native shows it in its own window when the vault
   * used last cannot be opened; a browser tab shows it in place of the app
   * when its vault is open in another tab or no longer exists.
   */
  import { onMount } from 'svelte';
  import { Popover } from 'bits-ui';
  import { SquarePen, TriangleAlert } from '@lucide/svelte';
  import { ModeWatcher, mode } from 'mode-watcher';
  import FieldError from '$lib/components/FieldError.svelte';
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
    type PickerFailure,
    type PickerVault
  } from '$lib/api/vault-picker';
  import { createProfile } from '$lib/api/profiles';
  import { isTauri } from '$lib/api/core';
  import { setLanguage, tUi } from '$lib/settings/i18n.svelte';
  import { tTabOrWindow } from '$lib/browser/installed';
  import VaultTile from '$lib/components/VaultTile.svelte';
  import { tooltip } from '$lib/actions/tooltip';
  import { toErrorMessage } from '$lib/api/errors';
  import type { BrowserPickerReason } from '$lib/browser/vaults';

  let { reason }: { reason?: BrowserPickerReason } = $props();

  /** The words the host and vault windows report a failed launch with. */
  const FAILURE_TEXT = new Map<string, Parameters<typeof tUi>[0]>([
    ['database_newer', 'vault.picker.reason.newer'],
    ['database_damaged', 'vault.picker.reason.damaged'],
    ['vault_busy', 'vault.picker.reason.busy'],
    ['vault_missing', 'vault.picker.reason.missing'],
    ['load_failed', 'vault.picker.reason.loadFailed'],
    ['start_failed', 'vault.picker.reason.startFailed'],
    ['exited', 'vault.picker.reason.exited'],
    ['timed_out', 'vault.picker.reason.timedOut']
  ]);
  const native = isTauri();

  let vaults = $state<PickerVault[]>([]);
  let failure = $state<PickerFailure>();
  let loading = $state(true);
  let busy = $state(false);
  let error = $state('');
  let name = $state('');
  let creating = $state(false);
  let appearance = $state<ThemeAppearance | null>(null);

  const failedVault = $derived(
    failure && vaults.find((entry) => entry.id === failure?.vaultId)
  );
  const failureText = $derived.by(() => {
    if (!failure) return '';
    const { reason, message } = failure;
    const key = reason && FAILURE_TEXT.get(reason);
    // A function keeps `$&` and the like in the message as written.
    return key
      ? tUi(key)
      : tUi('vault.picker.reason.unknown').replace('{message}', () => message);
  });
  const message = $derived.by(() => {
    if (reason?.kind === 'missing') return tUi('vault.picker.missing');
    if (failedVault)
      return tUi('vault.picker.failed').replace(
        '{name}',
        () => failedVault.name
      );
    if (reason?.kind !== 'otherTab') return tUi('vault.picker.message');
    const vault = vaults.find((entry) => entry.id === reason.id);
    if (!vault) return '';
    // The other tab may close while this one waits.
    return vault.inOtherTab
      ? tTabOrWindow(
          'vault.picker.otherTab',
          'vault.picker.otherWindow'
        ).replace('{name}', () => vault.name)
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
    let created: string | undefined;
    try {
      created = (await createProfile(name.trim())).id;
      name = '';
      creating = false;
      await refresh(true);
    } catch (cause) {
      error = toErrorMessage(cause);
    } finally {
      busy = false;
    }
    // A new vault that fails to open shows why in its entry, like any other.
    if (created) await open(created);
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
<!-- Native's window is about as wide as the column and starts it at the top;
     a browser tab centres the column at its content's height. -->
<div
  class="flex min-h-screen flex-col items-center justify-center bg-background p-6 text-foreground"
>
  <div class={['flex w-full max-w-lg flex-col', native && 'flex-1']}>
    <div class="flex items-center justify-between gap-2">
      <h1 class="text-xl font-semibold">{tUi('vault.picker.title')}</h1>
      <Popover.Root
        bind:open={creating}
        onOpenChange={(next) => {
          if (!next) name = '';
        }}
      >
        <Popover.Trigger>
          {#snippet child({ props })}
            <button
              {...props}
              type="button"
              class="inline-flex size-8 items-center justify-center rounded-md text-muted-foreground hover:bg-accent hover:text-foreground disabled:opacity-50"
              use:tooltip={tUi('vault.create')}
              aria-label={tUi('vault.create')}
              disabled={busy || loading}><SquarePen class="size-4" /></button
            >
          {/snippet}
        </Popover.Trigger>
        <Popover.Portal>
          <Popover.Content
            side="bottom"
            align="end"
            sideOffset={4}
            aria-label={tUi('vault.create')}
            class="z-[400] w-72 rounded-lg border border-border bg-popover p-2 text-popover-foreground shadow-overlay focus:outline-none"
          >
            <form
              class="flex gap-2"
              onsubmit={(event) => {
                event.preventDefault();
                void create();
              }}
            >
              <!-- svelte-ignore a11y_autofocus -->
              <input
                class="h-8 min-w-0 flex-1 rounded-md border border-input bg-background px-2.5 text-sm"
                aria-label={tUi('vault.create.placeholder')}
                placeholder={tUi('vault.create.placeholder')}
                bind:value={name}
                disabled={busy}
                autofocus
              />
              <button
                type="submit"
                class="h-8 rounded-md bg-primary px-3 text-sm text-primary-foreground disabled:opacity-50"
                disabled={busy || !name.trim()}
                >{tUi('vault.create.button')}</button
              >
            </form>
          </Popover.Content>
        </Popover.Portal>
      </Popover.Root>
    </div>
    <p class="mt-2 text-sm text-muted-foreground">{message}</p>
    {#if failure && !failedVault}
      <p class="mt-1 text-sm text-muted-foreground">{failureText}</p>
    {/if}
    {#if error}
      <FieldError class="mt-3 text-sm">{error}</FieldError>
      <button
        type="button"
        class="mt-2 self-start text-sm underline"
        disabled={busy}
        onclick={() => refresh()}>{tUi('vault.windows.retry')}</button
      >
    {/if}
    {#if loading && vaults.length === 0}
      <p class="mt-4 text-sm" role="status">{tUi('vault.windows.checking')}</p>
    {:else}
      <div class="my-4 flex flex-col gap-2">
        {#each vaults as vault (vault.id)}
          {@const failed = vault.id === failedVault?.id}
          <button
            type="button"
            class={[
              'flex flex-col gap-1.5 rounded-md border p-3 text-left text-sm disabled:opacity-50',
              failed
                ? 'border-warning-border bg-warning-subtle'
                : 'border-border hover:bg-accent'
            ]}
            disabled={busy || !vault.available}
            onclick={() => open(vault.id)}
            ><span class="flex w-full items-center gap-2.5"
              ><VaultTile
                id={vault.id}
                name={vault.name}
                color={vault.color}
              /><span class="min-w-0 truncate">{vault.name}</span
              >{#if !vault.available}<span class="text-muted-foreground"
                  >{tUi('vault.windows.unavailable')}</span
                >{:else if vault.inOtherTab}<span
                  class="ml-auto shrink-0 rounded-full bg-success-subtle px-1.5 py-0.5 text-[11px] font-medium leading-none text-success"
                  >{tTabOrWindow(
                    'vault.windows.otherTab',
                    'vault.windows.otherWindow'
                  )}</span
                >{/if}</span
            >{#if failed}<span class="flex gap-1.5 text-xs text-warning"
                ><TriangleAlert
                  class="mt-px size-3.5 shrink-0"
                  aria-hidden="true"
                /><span>{failureText}</span></span
              >{/if}</button
          >
        {/each}
      </div>
    {/if}
  </div>
</div>
