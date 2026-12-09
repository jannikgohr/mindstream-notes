<script lang="ts">
  /**
   * Mobile vault (profile) switcher — a full-screen surface driven by an
   * external `open` binding, opened from the unified options menu.
   *
   * Mirrors the desktop VaultSwitcher's lifecycle (switch / create /
   * rename / delete against the shared profiles store) but in the
   * mobile full-bleed dialog idiom. The one real divergence is applying
   * a switch: desktop relaunches through @tauri-apps/plugin-process,
   * which is desktop-only, so mobile reboots through the native Android
   * restart bridge (restartApp → src-tauri/src/app_restart.rs) instead.
   *
   * The unified options menu (MobileOptionsMenu) owns the trigger and
   * the nav-stack entry; this component is the controlled sheet. `open`
   * shows it and any dismissal reports back through `onClose`.
   *
   * A browser tab switches by loading the page on the other vault. QA and
   * the demo list their one vault without any rows that switch, rename or
   * delete, and without the create footer.
   */
  import { Dialog } from 'bits-ui';
  import { Check, Pencil, Plus, Trash2, X } from '@lucide/svelte';
  import { Button } from '$lib/components/ui/button';
  import VaultTile from '$lib/components/VaultTile.svelte';
  import { Input } from '$lib/components/ui/input';
  import { confirm, alert } from '$lib/components/confirm-dialog.svelte';
  import { isTauri } from '$lib/api';
  import { browserVaultsEnabled } from '$lib/browser/vaults';
  import { restartApp } from '$lib/api/system';
  import {
    createProfile,
    openProfileWindow,
    switchProfile,
    renameProfile,
    deleteProfile
  } from '$lib/api/profiles';
  import type { Profile } from '$lib/api/profiles';
  import { profilesState, loadProfiles } from '$lib/stores/profiles.svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { toErrorMessage } from '$lib/api/errors';
  import { tooltip } from '$lib/actions/tooltip';

  let { open = false, onClose }: { open?: boolean; onClose: () => void } =
    $props();

  // The UI fixtures, QA and the demo cannot create, rename, delete or switch
  // vaults, so those controls would report success without changing anything.
  const manageable = isTauri() || browserVaultsEnabled();

  let busy = $state(false);
  let creating = $state(false);
  let newName = $state('');
  let renamingId = $state<string | null>(null);
  let renameValue = $state('');
  let createInput: HTMLInputElement | null = $state(null);
  let renameInput: HTMLInputElement | null = $state(null);

  // Refresh the vault list on open and reset the inline edit affordances
  // on close so it reopens on the plain list rather than mid-edit.
  $effect(() => {
    if (open) {
      void loadProfiles();
    } else {
      creating = false;
      newName = '';
      renamingId = null;
      renameValue = '';
    }
  });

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
      message: tUi('vault.switch.devRestart.message').replace('{name}', name)
    });
  }

  async function confirmAndSwitch(id: string, name: string) {
    if (busy || id === profilesState.active) {
      onClose();
      return;
    }
    if (!isTauri()) {
      busy = true;
      try {
        await openProfileWindow(id, true);
      } catch (err) {
        await alert({
          title: tUi('vault.open.failed.title'),
          message: tUi('vault.open.failed.message').replace(
            '{error}',
            toErrorMessage(err)
          )
        });
      } finally {
        busy = false;
      }
      return;
    }
    const confirmed = await confirm({
      title: tUi('vault.switch.confirm.title'),
      message: tUi('vault.switch.confirm.message').replace('{name}', name),
      confirmLabel: tUi('vault.switch.confirm.button')
    });
    if (!confirmed) return;
    busy = true;
    try {
      await switchProfile(id);
      await loadProfiles();
      onClose();
      await finishSwitch(name);
    } catch (err) {
      console.error('[vault] switch failed', err);
      await alert({
        title: tUi('vault.switch.failed.title'),
        message: tUi('vault.switch.failed.message').replace(
          '{error}',
          toErrorMessage(err)
        )
      });
    } finally {
      busy = false;
    }
  }

  function startCreate() {
    creating = true;
    renamingId = null;
    newName = '';
    queueMicrotask(() => createInput?.focus());
  }

  function startRename(profile: Profile) {
    creating = false;
    renamingId = profile.id;
    renameValue = profile.name;
    queueMicrotask(() => renameInput?.select());
  }

  function canDeleteProfile(profile: Profile) {
    return (
      profile.id !== profilesState.active &&
      profile.id !== profilesState.indexActive
    );
  }

  async function submitRename() {
    const id = renamingId;
    const name = renameValue.trim();
    if (!id || !name || busy) return;
    busy = true;
    try {
      await renameProfile(id, name);
      renamingId = null;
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

  function onRenameKeydown(event: KeyboardEvent) {
    if (event.key === 'Enter') {
      event.preventDefault();
      void submitRename();
    } else if (event.key === 'Escape') {
      event.stopPropagation();
      renamingId = null;
    }
  }

  async function confirmAndDelete(profile: Profile) {
    if (busy || !canDeleteProfile(profile)) return;
    const confirmed = await confirm({
      title: tUi('vault.delete.confirm.title'),
      message: tUi('vault.delete.confirm.message').replace(
        '{name}',
        profile.name
      ),
      confirmLabel: tUi('vault.delete.confirm.button'),
      destructive: true,
      confirmDelaySeconds: 3
    });
    if (!confirmed) return;
    busy = true;
    try {
      await deleteProfile(profile.id);
      await loadProfiles();
    } catch (err) {
      console.error('[vault] delete failed', err);
      await alert({
        title: tUi('vault.delete.failed.title'),
        message: tUi('vault.delete.failed.message').replace(
          '{error}',
          toErrorMessage(err)
        )
      });
    } finally {
      busy = false;
    }
  }

  async function submitCreate() {
    const name = newName.trim();
    if (!name || busy) return;
    busy = true;
    try {
      const profile = await createProfile(name);
      busy = false;
      // Switch into the freshly-created vault (native re-confirms + reboots).
      await confirmAndSwitch(profile.id, profile.name);
    } catch (err) {
      console.error('[vault] create failed', err);
      busy = false;
      await alert({
        title: tUi('vault.create.failed.title'),
        message: tUi('vault.create.failed.message').replace(
          '{error}',
          toErrorMessage(err)
        )
      });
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

      <section class="flex-1 overflow-y-auto p-2">
        <div class="space-y-1">
          {#each profilesState.profiles as profile (profile.id)}
            {#if renamingId === profile.id}
              <div class="flex items-center gap-2 p-1">
                <Input
                  bind:ref={renameInput}
                  bind:value={renameValue}
                  class="h-11 flex-1 text-base"
                  disabled={busy}
                  onkeydown={onRenameKeydown}
                />
                <Button
                  variant="default"
                  class="h-11"
                  disabled={busy || renameValue.trim() === ''}
                  onclick={submitRename}
                >
                  {tUi('vault.rename.save')}
                </Button>
              </div>
            {:else if !manageable}
              <div
                class="flex items-center gap-3 rounded-lg px-3 py-3 text-base {profile.id ===
                profilesState.active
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
                {#if profile.id === profilesState.active}
                  <Check class="size-4 shrink-0 text-accent-brand" />
                {/if}
              </div>
            {:else}
              <div
                class="flex items-center rounded-lg {profile.id ===
                profilesState.active
                  ? 'bg-accent-brand/10'
                  : 'hover:bg-accent'}"
              >
                <button
                  type="button"
                  class="flex min-w-0 flex-1 items-center gap-3 px-3 py-3 text-left text-base"
                  disabled={busy}
                  onclick={() => confirmAndSwitch(profile.id, profile.name)}
                >
                  <VaultTile
                    id={profile.id}
                    name={profile.name}
                    color={profile.color}
                    class="size-6 rounded-md text-xs"
                  />
                  <span class="truncate">{profile.name}</span>
                  {#if profile.id === profilesState.active}
                    <Check class="size-4 shrink-0 text-accent-brand" />
                  {/if}
                </button>
                <div class="flex shrink-0 items-center gap-1 pr-2">
                  <button
                    type="button"
                    class="flex size-9 items-center justify-center rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
                    use:tooltip={tUi('vault.rename')}
                    aria-label={tUi('vault.rename')}
                    disabled={busy}
                    onclick={() => startRename(profile)}
                  >
                    <Pencil class="size-4" />
                  </button>
                  {#if canDeleteProfile(profile)}
                    <button
                      type="button"
                      class="flex size-9 items-center justify-center rounded-md text-muted-foreground hover:bg-accent hover:text-destructive"
                      use:tooltip={tUi('vault.delete')}
                      aria-label={tUi('vault.delete')}
                      disabled={busy}
                      onclick={() => confirmAndDelete(profile)}
                    >
                      <Trash2 class="size-4" />
                    </button>
                  {/if}
                </div>
              </div>
            {/if}
          {/each}
        </div>
      </section>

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
