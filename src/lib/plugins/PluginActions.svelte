<script lang="ts">
  /**
   * A plugin's shortcut icons, shown on its row in the overview and atop its
   * settings page. Left→right, each only when it applies:
   *   - docs (book)        — the read-only documentation modal (if the plugin
   *     ships `contributes.documentation`);
   *   - permissions        — a popover (a bottom sheet on phones) listing what
   *     the plugin may do;
   *   - settings (gear)    — the plugin's settings pane (enabled + contributes
   *     settings + the host passes `onOpenSettings`);
   *   - hotkeys (keyboard) — the hotkeys panel (enabled + publishes commands +
   *     the host passes `onOpenHotkeys`, which it omits on mobile).
   */
  import { Popover } from 'bits-ui';
  import {
    BookOpen,
    Keyboard,
    Settings as SettingsIcon,
    Shield
  } from '@lucide/svelte';
  import { tUi, type UiKey } from '$lib/settings/i18n.svelte';
  import { tooltip } from '$lib/actions/tooltip';
  import { isMobile } from '$lib/platform';
  import type { PluginOverviewEntry } from './manage.svelte';
  import PluginDocsDialog from './PluginDocsDialog.svelte';
  import PluginPermissionsSheet from './PluginPermissionsSheet.svelte';

  interface Props {
    entry: PluginOverviewEntry;
    onOpenSettings?: (id: string) => void;
    onOpenHotkeys?: (id: string) => void;
  }
  let { entry, onOpenSettings, onOpenHotkeys }: Props = $props();

  const mobile = isMobile();
  let docsOpen = $state(false);
  let permsOpen = $state(false);

  const showSettings = $derived(
    entry.enabled && entry.hasSettings && !!onOpenSettings
  );
  const showHotkeys = $derived(
    entry.enabled && entry.hasCommands && !!onOpenHotkeys
  );

  /** Human label for a permission id (falls back to the raw id if untranslated). */
  function permissionLabel(perm: string): string {
    return tUi(`plugins.permission.${perm}` as UiKey);
  }

  /**
   * The concrete binary names a native-execution permission covers, so the user
   * sees exactly which PATH executables a plugin may run — listed as sub-bullets
   * under the permission. Empty for every other permission.
   */
  function permissionBinaries(perm: string): string[] {
    if (perm === 'nativeTools.runDeclared') return entry.nativeToolBinaries;
    if (perm === 'nativeServices.run') return entry.nativeServiceBinaries;
    return [];
  }

  const permissionItems = $derived(
    entry.permissions.map((perm) => ({
      id: perm,
      label: permissionLabel(perm),
      binaries: permissionBinaries(perm)
    }))
  );

  // A full touch target on phones.
  const iconButton =
    'flex size-11 shrink-0 items-center desk:size-8 justify-center rounded-md text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring';
</script>

{#if entry.documentation.length > 0}
  <button
    type="button"
    class={iconButton}
    aria-label={tUi('plugins.docs.view')}
    use:tooltip={tUi('plugins.docs.view')}
    onclick={() => (docsOpen = true)}
  >
    <BookOpen class="size-5 desk:size-4" />
  </button>
{/if}

{#if mobile}
  <button
    type="button"
    class={iconButton}
    aria-label={tUi('plugins.permissions.title')}
    onclick={() => (permsOpen = true)}
  >
    <Shield class="size-5 desk:size-4" />
  </button>
{:else}
  <Popover.Root>
    <Popover.Trigger>
      {#snippet child({ props })}
        <button
          {...props}
          class={iconButton}
          aria-label={tUi('plugins.permissions.title')}
          use:tooltip={tUi('plugins.permissions.title')}
        >
          <Shield class="size-5 desk:size-4" />
        </button>
      {/snippet}
    </Popover.Trigger>
    <Popover.Portal>
      <Popover.Content
        sideOffset={6}
        class="z-[400] w-64 rounded-md border border-border bg-popover p-3 text-popover-foreground shadow-md focus:outline-none"
      >
        <p class="text-xs font-semibold">
          {tUi('plugins.permissions.title')}
        </p>
        {#if permissionItems.length > 0}
          <ul
            class="mt-1.5 list-disc space-y-1 pl-4 text-xs text-muted-foreground"
          >
            {#each permissionItems as perm (perm.id)}
              <li>
                {perm.label}
                {#if perm.binaries.length > 0}
                  <ul class="mt-0.5 list-disc space-y-0.5 pl-4">
                    {#each perm.binaries as binary (binary)}
                      <li>
                        <code class="font-mono">{binary}</code>
                      </li>
                    {/each}
                  </ul>
                {/if}
              </li>
            {/each}
          </ul>
        {:else}
          <p class="mt-1.5 text-xs text-muted-foreground">
            {tUi('plugins.permissions.none')}
          </p>
        {/if}
      </Popover.Content>
    </Popover.Portal>
  </Popover.Root>
{/if}

{#if showSettings}
  <button
    type="button"
    class={iconButton}
    aria-label={tUi('plugins.settings.open')}
    use:tooltip={tUi('plugins.settings.open')}
    onclick={() => onOpenSettings?.(entry.id)}
  >
    <SettingsIcon class="size-5 desk:size-4" />
  </button>
{/if}

{#if showHotkeys}
  <button
    type="button"
    class={iconButton}
    aria-label={tUi('plugins.hotkeys.open')}
    use:tooltip={tUi('plugins.hotkeys.open')}
    onclick={() => onOpenHotkeys?.(entry.id)}
  >
    <Keyboard class="size-5 desk:size-4" />
  </button>
{/if}

{#if entry.documentation.length > 0}
  <PluginDocsDialog
    bind:open={docsOpen}
    title={entry.name}
    pluginId={entry.id}
    sections={entry.documentation}
  />
{/if}

{#if mobile}
  <PluginPermissionsSheet
    bind:open={permsOpen}
    pluginName={entry.name}
    permissions={permissionItems}
  />
{/if}
