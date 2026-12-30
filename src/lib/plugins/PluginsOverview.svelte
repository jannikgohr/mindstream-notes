<script lang="ts">
  /**
   * Plugin management overview — one row per installed plugin (core +
   * third-party, enabled + disabled), styled after Obsidian's community-plugins
   * list: name + version + author + description on the left, a row of action
   * icons on the right.
   *
   * Right side: the shortcut icons (PluginActions), then a trash button that
   * uninstalls a third-party plugin (behind a confirm), then the enable toggle,
   * or an Approve button when the integrity gate disabled a third-party plugin.
   *
   * Toggling is optimistic + reactive (see manage.svelte.ts) so a plugin's
   * settings, create-menu templates and hotkeys appear/vanish live.
   */
  import { toErrorMessage } from '$lib/api/errors';
  import { onMount } from 'svelte';
  import { Trash2 } from '@lucide/svelte';
  import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  import { tooltip } from '$lib/actions/tooltip';
  import { confirm, alert } from '$lib/components/confirm-dialog.svelte';
  import {
    approvePluginAdmin,
    pluginOverview,
    refreshPluginAdmin,
    removePluginAdmin,
    setPluginEnabledAdmin,
    type PluginOverviewEntry
  } from './manage.svelte';
  import { isMobile } from '$lib/platform';
  import { isTauri } from '$lib/api/core';
  import { pluginsInstall } from '$lib/api/plugins';
  import { listProfiles } from '$lib/api/profiles';
  import { loadPlugins } from './load';
  import { SOURCE_BUILTIN, SOURCE_INSTALLED } from './source';
  import PluginActions from './PluginActions.svelte';
  import { shortName } from '$lib/utils';

  interface Props {
    /** Jump to a plugin's own settings pane. Omit to hide the settings icon. */
    onOpenSettings?: (id: string) => void;
    /** Jump to the hotkeys panel for a plugin. Omit (e.g. mobile) to hide it. */
    onOpenHotkeys?: (id: string) => void;
  }
  let { onOpenSettings, onOpenHotkeys }: Props = $props();

  onMount(() => {
    void refreshPluginAdmin();
  });

  const entries = $derived(pluginOverview());

  /** Confirm, then uninstall a third-party plugin. */
  async function requestDelete(entry: PluginOverviewEntry) {
    let vaultNames: string;
    try {
      vaultNames = (await listProfiles()).profiles
        .map((vault) => shortName(vault.name))
        .join(', ');
    } catch (err) {
      await showError(err);
      return;
    }
    const ok = await confirm({
      title: tUi('plugins.delete.confirm.title'),
      message: tUiFormat('plugins.delete.confirm.message', {
        name: shortName(entry.name),
        vaults: vaultNames
      }),
      confirmLabel: tUi('plugins.delete.confirm.confirm'),
      destructive: true
    });
    if (ok) await action(() => removePluginAdmin(entry.id));
  }

  let installing = $state(false);
  async function showError(err: unknown) {
    await alert({
      title: tUi('plugins.manage.error'),
      message: toErrorMessage(err)
    });
  }
  async function action(run: () => Promise<void>) {
    try {
      await run();
    } catch (err) {
      await showError(err);
    }
  }
  async function installPackage() {
    installing = true;
    try {
      const id = await pluginsInstall();
      if (id) {
        await loadPlugins();
        await refreshPluginAdmin();
      }
    } catch (err) {
      await showError(err);
    } finally {
      installing = false;
    }
  }

  function sourceLabel(source: string): string {
    return source === SOURCE_BUILTIN
      ? tUi('plugins.source.builtin')
      : tUi('plugins.source.installed');
  }

  /**
   * Signature status classes, or null to hide the chip. Only shown for
   * third-party plugins — a Core plugin is trusted by its bundled location, not
   * by a signature, so a signature chip there would be noise.
   */
  function signatureChip(
    source: string,
    status: string
  ): { label: string; class: string } | null {
    if (source === SOURCE_BUILTIN) return null;
    if (status === 'valid') {
      return {
        label: tUi('plugins.signature.valid'),
        class: 'border-success-border text-success'
      };
    }
    if (status === 'invalid') {
      return {
        label: tUi('plugins.signature.invalid'),
        class: 'border-destructive/40 text-destructive'
      };
    }
    return {
      label: tUi('plugins.signature.unsigned'),
      class: 'border-border text-muted-foreground'
    };
  }

  // Shared classes for the round ghost icon buttons in the action row; a
  // full touch target on phones.
  const iconButton =
    'flex size-11 shrink-0 items-center desk:size-8 justify-center rounded-md text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring';
</script>

<div class="mt-4">
  <p class="mb-3 text-sm text-muted-foreground">
    {tUi('plugins.manage.scope')}
  </p>
  {#if isTauri() && !isMobile()}
    <button
      type="button"
      disabled={installing}
      onclick={() => void installPackage()}
      class="mb-4 rounded-md border border-border px-3 py-1.5 text-sm hover:bg-accent disabled:opacity-50"
    >
      {tUi('plugins.manage.install')}
    </button>
  {/if}
  {#if entries.length === 0}
    <p class="py-6 text-center text-sm text-muted-foreground">
      {tUi('plugins.manage.empty')}
    </p>
  {:else}
    <div class="divide-y divide-border">
      {#each entries as entry (entry.id)}
        {@const sig = signatureChip(entry.source, entry.signatureStatus)}
        {@const gated =
          !entry.enabled &&
          !!entry.loadError &&
          entry.source === SOURCE_INSTALLED}
        {@const showTrash = entry.source === SOURCE_INSTALLED}
        <!-- On phones the details sit on top and the actions run below them
             as one row, the switch at its end; wider screens keep them side
             by side. -->
        <div
          role="group"
          aria-label={entry.name}
          class="flex flex-col gap-1 py-3 desk:flex-row desk:items-start desk:justify-between desk:gap-4"
        >
          <div class="min-w-0">
            <div class="flex flex-wrap items-center gap-2">
              <span class="text-sm font-medium" use:tooltip={entry.id}>
                {entry.name}
              </span>
              <span
                class="rounded border border-border px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide text-muted-foreground"
              >
                {sourceLabel(entry.source)}
              </span>
              {#if sig}
                <span
                  class="rounded border px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide {sig.class}"
                  use:tooltip={entry.signer
                    ? `${sig.label} · ${entry.signer.slice(0, 16)}…`
                    : sig.label}
                >
                  {sig.label}
                </span>
              {/if}
            </div>
            <p class="mt-0.5 text-xs text-muted-foreground">
              {tUi('plugins.version')}: {entry.version}
            </p>
            {#if entry.author}
              <p class="text-xs text-muted-foreground">
                {tUi('plugins.author')}
                {entry.author}
              </p>
            {/if}
            {#if entry.description}
              <p class="mt-1 text-xs text-muted-foreground">
                {entry.description}
              </p>
            {/if}
            {#if entry.loadError}
              <p class="mt-1 text-xs text-destructive">
                {tUi('plugins.manage.notLoaded')}: {entry.loadError}
              </p>
            {/if}
          </div>

          <div class="-ml-2 flex shrink-0 items-center gap-0.5 desk:ml-0">
            <PluginActions {entry} {onOpenSettings} {onOpenHotkeys} />

            {#if showTrash}
              <button
                type="button"
                class="{iconButton} hover:text-destructive"
                aria-label={tUi('plugins.delete')}
                use:tooltip={tUi('plugins.delete')}
                onclick={() => void requestDelete(entry)}
              >
                <Trash2 class="size-5 desk:size-4" />
              </button>
            {/if}

            {#if entry.missing}
              <span class="ml-auto text-xs text-muted-foreground desk:ml-0"
                >{tUi('plugins.manage.missing')}</span
              >
            {:else if gated}
              <button
                type="button"
                onclick={() => void action(() => approvePluginAdmin(entry.id))}
                class="ml-auto rounded-md bg-primary px-2.5 py-1 text-xs font-medium desk:ml-1 text-primary-foreground transition-colors hover:bg-primary/90 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
              >
                {tUi('plugins.manage.approve')}
              </button>
            {:else}
              <button
                type="button"
                role="switch"
                aria-checked={entry.enabled}
                aria-label={tUi('plugins.manage.toggle')}
                onclick={() =>
                  void action(() =>
                    setPluginEnabledAdmin(entry.id, !entry.enabled)
                  )}
                class="relative ml-auto inline-flex h-7 w-12 shrink-0 cursor-pointer items-center rounded-full border border-transparent transition-colors before:absolute before:-inset-2 before:content-[''] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 desk:ml-1 desk:h-5 desk:w-9 desk:before:hidden {entry.enabled
                  ? 'bg-accent-brand'
                  : 'bg-input'}"
              >
                <span
                  class="pointer-events-none block size-6 rounded-full shadow-sm ring-0 transition-transform desk:size-4 {entry.enabled
                    ? 'translate-x-5.5 bg-white desk:translate-x-4.5'
                    : 'translate-x-0.5 bg-background'}"
                ></span>
              </button>
            {/if}
          </div>
        </div>
      {/each}
    </div>
  {/if}
</div>
