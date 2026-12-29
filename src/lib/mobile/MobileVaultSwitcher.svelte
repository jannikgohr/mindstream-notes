<script lang="ts">
  /**
   * Mobile vault (profile) switcher — a bottom sheet driven by an external
   * `open` binding, opened from the vault tile in the top bar.
   *
   * Tapping a row selects it; the panel under the list shows the selected
   * vault's full name, account and note count, and its actions. It opens on
   * the current vault. Mirrors the desktop VaultSwitcher's lifecycle (switch
   * / create / rename / delete against the shared profiles store). The one
   * real divergence is applying a switch: desktop relaunches through
   * @tauri-apps/plugin-process, which is desktop-only, so mobile reboots
   * through the native Android restart bridge (restartApp →
   * src-tauri/src/app_restart.rs) instead.
   *
   * A browser tab switches by loading the page on the other vault, and a
   * vault another tab owns shows as open there. QA and the demo list their
   * one vault without the panel and without the create footer.
   */
  import { Dialog } from 'bits-ui';
  import { Check, Pencil, Plus, Trash2, X } from '@lucide/svelte';
  import { Button } from '$lib/components/ui/button';
  import VaultTile from '$lib/components/VaultTile.svelte';
  import VaultDetails from '$lib/components/VaultDetails.svelte';
  import { Input } from '$lib/components/ui/input';
  import { confirm, alert } from '$lib/components/confirm-dialog.svelte';
  import { isTauri } from '$lib/api';
  import { browserVaultsEnabled } from '$lib/browser/vaults';
  import { restartApp } from '$lib/api/system';
  import { flushPendingEditorSaves } from '$lib/editor/suspend-flush';
  import {
    createProfile,
    openProfileWindow,
    switchProfile,
    renameProfile,
    deleteProfile
  } from '$lib/api/profiles';
  import type { Profile } from '$lib/api/profiles';
  import { profilesState, loadProfiles } from '$lib/stores/profiles.svelte';
  import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  import { toErrorMessage } from '$lib/api/errors';
  import { vaultSummaries, type VaultSummary } from '$lib/api/vault-summary';
  import { currentVaultSummary } from '$lib/vaults/summary.svelte';
  import { VaultMenu } from '$lib/vaults/menu.svelte';
  import { tTabOrWindow } from '$lib/browser/installed';
  import { vaultFailureText } from '$lib/vaults/open-elsewhere';
  import { shortName } from '$lib/utils';

  let { open = false, onClose }: { open?: boolean; onClose: () => void } =
    $props();

  // The UI fixtures, QA and the demo cannot create, rename, delete or switch
  // vaults, so those controls would report success without changing anything.
  const manageable = isTauri() || browserVaultsEnabled();
  const browser = !isTauri();

  let busy = $state(false);
  let creating = $state(false);
  let newName = $state('');
  let renaming = $state(false);
  let renameValue = $state('');
  let createInput: HTMLInputElement | null = $state(null);
  let renameInput: HTMLInputElement | null = $state(null);
  let selectedId = $state<string | null>(null);
  let summaries = $state<Record<string, VaultSummary>>({});
  // Only a browser reports vaults open elsewhere: the Android app runs one.
  const windows = new VaultMenu();

  const selected = $derived(
    profilesState.profiles.find(
      (profile) => profile.id === (selectedId ?? profilesState.active)
    )
  );
  const selectedIsCurrent = $derived(selected?.id === profilesState.active);
  const selectedOpenElsewhere = $derived(
    !!selected && !selectedIsCurrent && !!windows.status(selected.id)
  );

  // Refresh on open and reset on close, so the sheet reopens on the current
  // vault rather than mid-edit.
  $effect(() => {
    if (!open) {
      windows.invalidate();
      creating = false;
      newName = '';
      renaming = false;
      renameValue = '';
      selectedId = null;
      return;
    }
    void loadProfiles();
    if (!manageable) return;
    void windows.refresh();
    vaultSummaries().then(
      (loaded) => (summaries = loaded),
      (err) => console.warn('[vault] summaries unavailable', err)
    );
    // As the desktop menu does: a tab that closed lets its vault go a moment
    // later, and the sheet may be what sent the user there.
    let polling = false;
    const timer = setInterval(() => {
      if (busy || polling || windows.checking) return;
      polling = true;
      void windows.refresh().finally(() => (polling = false));
    }, 3000);
    return () => clearInterval(timer);
  });

  function select(profile: Profile) {
    if (busy) return;
    selectedId = profile.id;
    renaming = false;
    creating = false;
  }

  function summaryOf(profile: Profile) {
    return profile.id === profilesState.active
      ? currentVaultSummary()
      : summaries[profile.id];
  }

  /**
   * Apply a completed switch by rebooting into the new vault. On Android
   * the native restart bridge kills and relaunches the process, so a
   * successful call never returns. Outside Tauri (browser dev with a
   * mobile UA) or if the restart command is unavailable, fall back to
   * telling the user to relaunch manually.
   */
  async function finishSwitch(name: string) {
    if (isTauri()) {
      try {
        await restartApp();
        return;
      } catch (err) {
        console.error('[vault] native restart failed', err);
      }
    }
    await alert({
      title: tUi('vault.switch.devRestart.title'),
      message: tUiFormat('vault.switch.devRestart.message', {
        name: shortName(name)
      })
    });
  }

  /** The button says the app restarts, so it asks nothing more. */
  async function openSelected(profile: Profile) {
    if (busy || profile.id === profilesState.active) return;
    busy = true;
    try {
      if (browser) {
        await openProfileWindow(profile.id, true);
        return;
      }
      // The restart ends the process, so nothing can be saved after it.
      await flushPendingEditorSaves();
      await switchProfile(profile.id);
      await loadProfiles();
      onClose();
      await finishSwitch(profile.name);
    } catch (err) {
      console.error('[vault] switch failed', err);
      await alert({
        title: tUi(
          browser ? 'vault.open.failed.title' : 'vault.switch.failed.title'
        ),
        message: vaultFailureText(
          err,
          browser ? 'vault.open.failed.message' : 'vault.switch.failed.message'
        )
      });
    } finally {
      busy = false;
    }
  }

  function startCreate() {
    creating = true;
    renaming = false;
    newName = '';
    queueMicrotask(() => createInput?.focus());
  }

  function startRename(profile: Profile) {
    creating = false;
    renaming = true;
    renameValue = profile.name;
    queueMicrotask(() => renameInput?.select());
  }

  function canDeleteProfile(profile: Profile) {
    return (
      profile.id !== profilesState.active &&
      profile.id !== profilesState.indexActive &&
      !windows.status(profile.id)
    );
  }

  async function submitRename(profile: Profile) {
    const name = renameValue.trim();
    if (!name || busy) return;
    busy = true;
    try {
      await renameProfile(profile.id, name);
      renaming = false;
      await loadProfiles();
    } catch (err) {
      console.error('[vault] rename failed', err);
      await alert({
        title: tUi('vault.rename.failed.title'),
        message: tUi('vault.rename.failed.message').replace(
          '{error}',
          toErrorMessage(err)
        )
      });
    } finally {
      busy = false;
    }
  }

  function onRenameKeydown(event: KeyboardEvent, profile: Profile) {
    if (event.key === 'Enter') {
      event.preventDefault();
      void submitRename(profile);
    } else if (event.key === 'Escape') {
      event.stopPropagation();
      renaming = false;
    }
  }

  async function confirmAndDelete(profile: Profile) {
    if (busy || !canDeleteProfile(profile)) return;
    const confirmed = await confirm({
      title: tUi('vault.delete.confirm.title'),
      message: tUiFormat('vault.delete.confirm.message', {
        name: shortName(profile.name)
      }),
      confirmLabel: tUi('vault.delete.confirm.button'),
      destructive: true,
      confirmDelaySeconds: 3
    });
    if (!confirmed) return;
    busy = true;
    try {
      await deleteProfile(profile.id);
      selectedId = null;
      await loadProfiles();
    } catch (err) {
      console.error('[vault] delete failed', err);
      await alert({
        title: tUi('vault.delete.failed.title'),
        message: vaultFailureText(err, 'vault.delete.failed.message')
      });
    } finally {
      busy = false;
    }
  }

  /** A new vault is selected, not opened: opening restarts the app. */
  async function submitCreate() {
    const name = newName.trim();
    if (!name || busy) return;
    busy = true;
    try {
      const profile = await createProfile(name);
      await loadProfiles();
      creating = false;
      newName = '';
      selectedId = profile.id;
    } catch (err) {
      console.error('[vault] create failed', err);
      await alert({
        title: tUi('vault.create.failed.title'),
        message: tUi('vault.create.failed.message').replace(
          '{error}',
          toErrorMessage(err)
        )
      });
    } finally {
      busy = false;
    }
  }

  function onCreateKeydown(event: KeyboardEvent) {
    if (event.key === 'Enter') {
      event.preventDefault();
      void submitCreate();
    } else if (event.key === 'Escape') {
      event.stopPropagation();
      creating = false;
    }
  }
</script>

<Dialog.Root
  {open}
  onOpenChange={(o: boolean) => {
    if (!o) onClose();
  }}
>
  <Dialog.Portal>
    <!-- A bottom sheet, like the other mobile overlays, opened from the vault
         tile in the top bar. -->
    <Dialog.Overlay class="fixed inset-0 z-50 bg-scrim" />
    <Dialog.Content
      class="mobile-sheet safe-bottom safe-x fixed inset-x-0 bottom-0 z-50 flex max-h-[85dvh] flex-col overflow-hidden rounded-t-2xl border border-border bg-surface-1 text-foreground shadow-overlay focus:outline-none"
    >
      <header
        class="flex h-12 shrink-0 items-center justify-between border-b border-border bg-surface-0 pl-5 pr-2"
      >
        <Dialog.Title class="truncate text-sm font-medium">
          {tUi('vault.title')}
        </Dialog.Title>
        <Dialog.Close
          class="flex size-9 items-center justify-center rounded-md text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          aria-label={tUi('close')}
        >
          <X class="size-5" />
        </Dialog.Close>
      </header>

      <section class="min-h-0 flex-1 overflow-y-auto p-2">
        <div class="space-y-1">
          {#each profilesState.profiles as profile (profile.id)}
            {@const current = profile.id === profilesState.active}
            {@const status = current ? undefined : windows.status(profile.id)}
            {#if manageable}
              <button
                type="button"
                class="flex w-full min-w-0 items-center gap-3 rounded-lg px-3 py-3 text-left text-base {selected?.id ===
                profile.id
                  ? 'bg-accent text-accent-foreground'
                  : 'hover:bg-accent/60'}"
                aria-pressed={selected?.id === profile.id}
                aria-current={current ? 'true' : undefined}
                disabled={busy}
                onclick={() => select(profile)}
              >
                <VaultTile
                  id={profile.id}
                  name={profile.name}
                  color={profile.color}
                  class="size-6 rounded-md text-xs"
                />
                <span class="min-w-0 flex-1 truncate">{profile.name}</span>
                {#if current}
                  <Check class="size-4 shrink-0 text-accent-brand" />
                {:else if status}
                  <span
                    class="shrink-0 rounded-full bg-success-subtle px-2 py-0.5 text-xs font-medium text-success"
                  >
                    {tUi('vault.windows.ready')}
                  </span>
                {/if}
              </button>
            {:else}
              <div
                class="flex items-center gap-3 rounded-lg px-3 py-3 text-base {current
                  ? 'bg-accent-brand/10'
                  : ''}"
              >
                <VaultTile
                  id={profile.id}
                  name={profile.name}
                  color={profile.color}
                  class="size-6 rounded-md text-xs"
                />
                <span class="truncate">{profile.name}</span>
                {#if current}
                  <Check class="size-4 shrink-0 text-accent-brand" />
                {/if}
              </div>
            {/if}
          {/each}
        </div>
      </section>

      {#if manageable && selected}
        <section
          class="shrink-0 space-y-3 border-t border-border bg-surface-0 px-4 py-4 text-sm"
          aria-label={selected.name}
        >
          {#if renaming}
            <div class="flex items-center gap-2">
              <Input
                bind:ref={renameInput}
                bind:value={renameValue}
                aria-label={tUi('vault.rename')}
                class="h-11 flex-1 text-base"
                disabled={busy}
                onkeydown={(event) => onRenameKeydown(event, selected)}
              />
              <Button
                variant="default"
                class="h-11"
                disabled={busy || renameValue.trim() === ''}
                onclick={() => submitRename(selected)}
              >
                {tUi('vault.rename.save')}
              </Button>
            </div>
          {:else}
            <div class="flex items-start gap-3">
              <VaultTile
                id={selected.id}
                name={selected.name}
                color={selected.color}
                class="size-6 rounded-md text-xs"
              />
              <p class="min-w-0 text-base font-medium [overflow-wrap:anywhere]">
                {selected.name}
              </p>
            </div>
          {/if}
          <div class="space-y-1.5">
            <VaultDetails summary={summaryOf(selected)} iconClass="size-4" />
          </div>
          <!-- Without an Open button the panel's one action sits on the right
               instead of spanning the sheet. Every button keeps one height,
               so the panel does not change size between vaults. -->
          <div class="flex flex-wrap items-center gap-2 pt-1">
            {#if renaming}
              <Button
                variant="outline"
                class="ml-auto h-11"
                disabled={busy}
                onclick={() => (renaming = false)}
              >
                {tUi('vault.open.cancel')}
              </Button>
            {:else if selectedOpenElsewhere}
              <p class="min-w-0 flex-1 text-muted-foreground">
                {tTabOrWindow(
                  'vault.windows.otherTab',
                  'vault.windows.otherWindow'
                )}
              </p>
            {:else if !selectedIsCurrent}
              <Button
                class="h-11 flex-1"
                disabled={busy}
                onclick={() => openSelected(selected)}
              >
                {tUi(
                  browser ? 'vault.open.short' : 'vault.switch.confirm.button'
                )}
              </Button>
            {/if}
            {#if !renaming}
              <Button
                variant="outline"
                class="h-11 {selectedIsCurrent || selectedOpenElsewhere
                  ? 'ml-auto'
                  : ''}"
                disabled={busy}
                onclick={() => startRename(selected)}
              >
                <Pencil class="size-4" />
                {tUi('vault.rename.short')}
              </Button>
            {/if}
            {#if !renaming && canDeleteProfile(selected)}
              <Button
                variant="outline"
                class="h-11 text-destructive hover:text-destructive"
                disabled={busy || windows.checking}
                onclick={() => confirmAndDelete(selected)}
              >
                <Trash2 class="size-4" />
                {tUi('vault.delete.short')}
              </Button>
            {/if}
          </div>
        </section>
      {/if}

      {#if manageable}
        <footer class="shrink-0 border-t border-border p-2">
          {#if creating}
            <div class="flex items-center gap-2">
              <Input
                bind:ref={createInput}
                bind:value={newName}
                placeholder={tUi('vault.create.placeholder')}
                class="h-11 flex-1 text-base"
                disabled={busy}
                onkeydown={onCreateKeydown}
              />
              <Button
                variant="default"
                class="h-11"
                disabled={busy || newName.trim() === ''}
                onclick={submitCreate}
              >
                {tUi('vault.create.button')}
              </Button>
            </div>
          {:else}
            <button
              type="button"
              class="flex w-full items-center gap-3 rounded-md px-3 py-3 text-left text-base hover:bg-accent hover:text-accent-foreground"
              disabled={busy}
              onclick={startCreate}
            >
              <Plus class="size-5 shrink-0" />
              <span>{tUi('vault.create')}</span>
            </button>
          {/if}
        </footer>
      {/if}
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>
