<script lang="ts">
  /**
   * Top-bar vault (profile) switcher. Sits right of the app title.
   *
   * The current vault name is always shown next to its letter tile
   * (VaultTile), which tells vaults apart at a glance.
   *
   * Click: opens a dropdown (same outside-pointerdown + Escape pattern as
   * NotificationCenter) listing every vault with the active one checked.
   * A row opens its vault the way the opening setting says; the row's
   * menu (its button or a right-click) holds the other ways to open it,
   * rename and delete. Hovering a row, or focusing it from the keyboard,
   * shows a card with the vault's full name, account and note count.
   * Supervised workers open/focus vault windows through the coordinator.
   * Direct devices retain their restart flow. Menu observations never grant
   * ownership; the native action rechecks the target.
   *
   * A browser tab opens one vault and keeps it; another vault opens in this
   * tab (a page load) or a new one, and a vault another tab owns shows as
   * open there. QA and the demo keep one vault and only show its name.
   */
  import { onMount } from 'svelte';
  import {
    AppWindow,
    ArrowLeftRight,
    Check,
    ChevronDown,
    Ellipsis,
    ExternalLink,
    Pencil,
    Plus,
    Trash2
  } from '@lucide/svelte';
  import ContextMenu from '$lib/components/ContextMenu.svelte';
  import type { MenuItem } from '$lib/components/context-menu-types';
  import { tooltip } from '$lib/actions/tooltip';
  import { Button } from '$lib/components/ui/button';
  import VaultTile from '$lib/components/VaultTile.svelte';
  import VaultPreviewCard from '$lib/components/VaultPreviewCard.svelte';
  import { vaultSummaries, type VaultSummary } from '$lib/api/vault-summary';
  import { currentVaultSummary } from '$lib/vaults/summary.svelte';
  import {
    NewTabBlockedError,
    vaultFailureText
  } from '$lib/vaults/open-elsewhere';
  import { runsInstalled } from '$lib/browser/installed';
  import { Input } from '$lib/components/ui/input';
  import { confirm, alert } from '$lib/components/confirm-dialog.svelte';
  import { isTauri } from '$lib/api';
  import { browserVaultsEnabled } from '$lib/browser/vaults';
  import {
    createProfile,
    switchProfile,
    renameProfile,
    deleteProfile
  } from '$lib/api/profiles';
  import type { Profile } from '$lib/api/profiles';
  import {
    profilesState,
    loadProfiles,
    currentProfile
  } from '$lib/stores/profiles.svelte';
  import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  import { toErrorMessage } from '$lib/api/errors';
  import { VaultWindowStatus } from '$lib/api/vault-window-state';
  import { VaultMenu, type VaultOpenMode } from '$lib/vaults/menu.svelte';
  import { getSettingValue, setSettingValue } from '$lib/settings/store.svelte';
  import { shortName } from '$lib/utils';

  let open = $state(false);
  let creating = $state(false);
  let busy = $state(false);
  let newName = $state('');
  let renamingId = $state<string | null>(null);
  let renameValue = $state('');
  let root: HTMLDivElement | null = $state(null);
  let createInput: HTMLInputElement | null = $state(null);
  let renameInput: HTMLInputElement | null = $state(null);
  const windows = new VaultMenu();
  let choice = $state<{ id: string; name: string } | null>(null);
  let rememberChoice = $state(false);
  let rowMenu = $state<{
    profile: Profile;
    x: number;
    y: number;
    trigger: HTMLElement | null;
  } | null>(null);
  let summaries = $state<Record<string, VaultSummary>>({});
  let preview = $state<{ id: string; anchor: HTMLElement } | null>(null);
  let previewTimer: ReturnType<typeof setTimeout> | undefined;
  let previewHiddenAt = Number.NEGATIVE_INFINITY;
  const previewId = $props.id();
  const PREVIEW_DELAY_MS = 400;

  const current = $derived(currentProfile());
  const currentName = $derived(current?.name ?? tUi('vault.unknown'));
  // The UI fixtures, QA and the demo cannot create, rename, delete or switch
  // vaults, so those controls would report success without changing anything.
  const browser = !isTauri();
  // An installed web app has no tabs; each vault opens in its one window.
  const installed = browser && runsInstalled();
  const manageable = isTauri() || browserVaultsEnabled();

  // Tinted like the app's other status chips. Plain muted text next to the
  // row's icon buttons read as one more action ("Open") rather than a state.
  const STATUS_BADGE: Record<VaultWindowStatus, string> = {
    [VaultWindowStatus.Ready]: 'bg-success-subtle text-success',
    [VaultWindowStatus.Starting]: 'bg-info-subtle text-info',
    [VaultWindowStatus.Unavailable]: 'bg-warning-subtle text-warning'
  };

  function toggle() {
    if (busy) return;
    if (open) close();
    else {
      open = true;
      void refreshWindows();
      vaultSummaries().then(
        (loaded) => (summaries = loaded),
        (err) => console.warn('[vault] summaries unavailable', err)
      );
    }
  }

  function showPreview(id: string, anchor: HTMLElement, now = false) {
    clearTimeout(previewTimer);
    if (rowMenu || renamingId) return;
    // Moving from row to row swaps the card at once, as tooltips do.
    const warm =
      preview !== null ||
      performance.now() - previewHiddenAt < PREVIEW_DELAY_MS;
    if (now || warm) preview = { id, anchor };
    else
      previewTimer = setTimeout(
        () => (preview = { id, anchor }),
        PREVIEW_DELAY_MS
      );
  }

  function hidePreview() {
    clearTimeout(previewTimer);
    if (preview) previewHiddenAt = performance.now();
    preview = null;
  }

  async function refreshWindows() {
    if (await windows.refresh()) await loadProfiles();
  }

  function windowStatus(id: string) {
    return windows.status(id);
  }

  function openRowMenu(profile: Profile, event: MouseEvent) {
    event.preventDefault();
    event.stopPropagation();
    hidePreview();
    const trigger = event.currentTarget as HTMLElement;
    if (event.type === 'contextmenu') {
      rowMenu = { profile, x: event.clientX, y: event.clientY, trigger: null };
      return;
    }
    if (rowMenu?.trigger === trigger) {
      rowMenu = null;
      return;
    }
    const rect = trigger.getBoundingClientRect();
    rowMenu = { profile, x: rect.left, y: rect.bottom + 4, trigger };
  }

  /** The ways to open a vault that the row's click may not take. */
  function openItems(profile: Profile): MenuItem[] {
    if (!windows.view?.supervised || profile.id === profilesState.active)
      return [];
    const disabled = busy || windows.checking;
    const open = (mode: VaultOpenMode) => () =>
      void selectProfile(profile.id, profile.name, mode);
    const status = windowStatus(profile.id);
    if (status) {
      // A tab cannot bring another tab forward; the row's badge says where
      // the vault is open.
      if (browser) return [];
      const ready = status === VaultWindowStatus.Ready;
      return [
        {
          label: tUi(ready ? 'vault.open.focus' : 'vault.open.newWindow'),
          icon: ready ? AppWindow : ExternalLink,
          disabled,
          onSelect: open('newWindow')
        }
      ];
    }
    const here: MenuItem = {
      label: tUi(
        browser && !installed ? 'vault.open.thisTab' : 'vault.open.thisWindow'
      ),
      icon: ArrowLeftRight,
      disabled,
      onSelect: open('thisWindow')
    };
    if (installed) return [here];
    return [
      here,
      {
        label: tUi(browser ? 'vault.open.newTab' : 'vault.open.newWindow'),
        icon: ExternalLink,
        disabled,
        onSelect: open('newWindow')
      }
    ];
  }

  function rowMenuItems(profile: Profile): (MenuItem | 'separator')[] {
    const items: (MenuItem | 'separator')[] = openItems(profile);
    if (items.length) items.push('separator');
    items.push({
      label: tUi('vault.rename'),
      icon: Pencil,
      disabled: busy,
      onSelect: () => startRename(profile)
    });
    if (showsDelete(profile))
      items.push({
        label: tUi('vault.delete'),
        icon: Trash2,
        destructive: true,
        disabled: busy || windows.checking,
        onSelect: () => void confirmAndDelete(profile)
      });
    return items;
  }

  async function selectProfile(
    id: string,
    name: string,
    explicit?: VaultOpenMode,
    event?: MouseEvent
  ) {
    if (busy || windows.checking || !windows.view) return;
    if (id === profilesState.active) {
      close();
      return;
    }
    if (!windows.view.supervised) {
      await confirmAndSwitch(id, name);
      return;
    }
    // An installed app never opens a second window, even for a vault the
    // menu saw open elsewhere: that window may have let it go since.
    const mode = installed
      ? 'thisWindow'
      : (explicit ??
        windows.decision(
          id,
          // A tab switches with a page load and loses nothing, so it doesn't ask.
          browser ? 'thisWindow' : getSettingValue('general.vaultOpening'),
          event?.ctrlKey || event?.metaKey
        ));
    if (mode === 'ask') {
      choice = { id, name };
      rememberChoice = false;
      return;
    }
    busy = true;
    try {
      if (choice?.id === id && rememberChoice)
        await setSettingValue('general.vaultOpening', mode);
      await windows.open(id, mode);
      close();
    } catch (err) {
      if (err instanceof NewTabBlockedError) {
        busy = false;
        const here = await confirm({
          title: tUi('vault.open.failed.title'),
          message: tUiFormat('vault.open.blocked', { name: shortName(name) }),
          confirmLabel: tUi('vault.open.thisTab')
        });
        if (here) await selectProfile(id, name, 'thisWindow');
        return;
      }
      await alert({
        title: tUi('vault.open.failed.title'),
        message: vaultFailureText(err, 'vault.open.failed.message')
      });
      if (open) await refreshWindows();
    } finally {
      busy = false;
    }
  }

  function close() {
    windows.invalidate();
    open = false;
    creating = false;
    newName = '';
    renamingId = null;
    renameValue = '';
    choice = null;
    rememberChoice = false;
    rowMenu = null;
    hidePreview();
  }

  /**
   * Apply a completed switch. A packaged build relaunches into the new
   * vault. Under `tauri dev` the Tauri CLI owns the process *and* the
   * Vite dev server, so a relaunched instance is torn straight back down
   * (window flashes open then closes) — there's no app-side fix for that,
   * so we tell the user to restart manually instead. No-op outside Tauri.
   */
  async function finishSwitch(name: string) {
    if (!isTauri()) return;
    if (import.meta.env.DEV) {
      await alert({
        title: tUi('vault.switch.devRestart.title'),
        message: tUiFormat('vault.switch.devRestart.message', {
          name: shortName(name)
        })
      });
      return;
    }
    const { relaunch } = await import('@tauri-apps/plugin-process');
    await relaunch();
  }

  async function confirmAndSwitch(id: string, name: string) {
    if (busy || id === profilesState.active) {
      close();
      return;
    }
    const confirmed = await confirm({
      title: tUi('vault.switch.confirm.title'),
      message: tUiFormat('vault.switch.confirm.message', {
        name: shortName(name)
      }),
      confirmLabel: tUi('vault.switch.confirm.button')
    });
    if (!confirmed) return;
    busy = true;
    try {
      await switchProfile(id);
      await loadProfiles();
      close();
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
    if (busy || windows.checking || !windows.view) return;
    creating = true;
    renamingId = null;
    newName = '';
    // Focus the field once it renders.
    queueMicrotask(() => createInput?.focus());
  }

  function startRename(profile: Profile) {
    hidePreview();
    creating = false;
    renamingId = profile.id;
    renameValue = profile.name;
    queueMicrotask(() => renameInput?.select());
  }

  function canDeleteProfile(profile: Profile) {
    return (
      profile.id !== profilesState.active &&
      profile.id !== profilesState.indexActive &&
      windows.canDelete(profile.id)
    );
  }

  /**
   * Whether the row offers deletion at all. Unlike `canDeleteProfile` this
   * ignores an in-flight check, so the button is disabled rather than removed
   * and the row's other buttons keep their place.
   */
  function showsDelete(profile: Profile) {
    return (
      profile.id !== profilesState.active &&
      profile.id !== profilesState.indexActive &&
      windows.view !== null &&
      !windowStatus(profile.id)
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

  async function submitCreate() {
    const name = newName.trim();
    if (!name || busy || windows.checking || !windows.view) return;
    busy = true;
    try {
      const profile = await createProfile(name);
      if (windows.view.supervised) {
        creating = false;
        newName = '';
        await loadProfiles();
        busy = false;
        await selectProfile(profile.id, profile.name);
      } else if (import.meta.env.DEV) {
        // Dev can't relaunch into the new vault (see finishSwitch), so
        // instead of a dead-end switch prompt we just refresh the list
        // and keep the menu open — the new vault appears immediately and
        // the user can switch when they next restart.
        creating = false;
        newName = '';
        await loadProfiles();
        busy = false;
      } else {
        // Packaged: switch into the new vault, which re-confirms and
        // relaunches.
        busy = false;
        await confirmAndSwitch(profile.id, profile.name);
      }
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
      // Collapse the inline field first; let the panel stay open.
      event.stopPropagation();
      creating = false;
    }
  }

  function handleDocumentPointerDown(event: PointerEvent) {
    if (!open || !root) return;
    if (event.target instanceof Node && !root.contains(event.target)) {
      close();
    }
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.key !== 'Escape') return;
    // The row menu closes on its own; the dropdown stays open behind it.
    if (rowMenu) return;
    close();
  }

  onMount(() => {
    void loadProfiles();
    document.addEventListener('pointerdown', handleDocumentPointerDown, true);
    document.addEventListener('keydown', handleKeydown);
    return () => {
      document.removeEventListener(
        'pointerdown',
        handleDocumentPointerDown,
        true
      );
      document.removeEventListener('keydown', handleKeydown);
    };
  });

  $effect(() => {
    if (!open) return;
    // A poll no longer raises `windows.checking`, so overlap is tracked here:
    // a slow coordinator must not have each poll superseded by the next.
    let polling = false;
    const timer = setInterval(() => {
      if (busy || polling || windows.checking) return;
      polling = true;
      void refreshWindows().finally(() => {
        polling = false;
      });
    }, 3000);
    return () => clearInterval(timer);
  });
</script>

<div bind:this={root} class="vault-switcher relative min-w-0">
  {#if manageable}
    <Button
      variant="ghost"
      size="sm"
      class="h-8 w-full justify-start gap-2 pl-2 pr-0 text-xs"
      onclick={toggle}
      title={currentName}
      aria-label={tUi('vault.switch')}
      aria-expanded={open}
      disabled={busy}
    >
      <VaultTile
        id={current?.id ?? ''}
        name={current?.name ?? ''}
        color={current?.color}
      />
      <span class="min-w-0 flex-1 truncate text-left">{currentName}</span>
      <!-- The same 28px box as the file-tree toolbar's menu button below, so
           both chevrons sit in one column. -->
      <span class="flex w-7 shrink-0 justify-center text-muted-foreground">
        <ChevronDown class="size-3.5" />
      </span>
    </Button>
  {:else}
    <div
      class="flex h-8 w-full items-center gap-2 pl-2 text-xs"
      use:tooltip={currentName}
    >
      <VaultTile
        id={current?.id ?? ''}
        name={current?.name ?? ''}
        color={current?.color}
      />
      <span class="min-w-0 flex-1 truncate">{currentName}</span>
    </div>
  {/if}

  {#if open && manageable}
    <div
      class="absolute left-0 top-[calc(100%+0.375rem)] z-300 w-64 overflow-hidden rounded-md border border-border bg-popover text-popover-foreground shadow-lg"
    >
      <div
        class="flex items-center justify-between gap-2 border-b border-border px-3 py-2"
      >
        <p class="text-xs font-medium text-muted-foreground">
          {tUi('vault.title')}
        </p>
        <!-- In the header so the brief first check cannot push the rows down
             and back up again. -->
        {#if windows.checking && !windows.view}
          <p class="truncate text-xs text-muted-foreground" role="status">
            {tUi('vault.windows.checking')}
          </p>
        {/if}
      </div>

      <div class="max-h-80 overflow-y-auto p-1">
        {#if choice}
          <div
            class="space-y-2 border-b border-border p-2"
            role="group"
            aria-label={tUi('vault.open.choose')}
          >
            <p class="text-sm font-medium">{choice.name}</p>
            <div class="flex flex-col gap-1">
              <Button
                size="sm"
                disabled={busy || windows.checking}
                onclick={() =>
                  choice && selectProfile(choice.id, choice.name, 'thisWindow')}
                >{tUi('vault.open.thisWindow')}</Button
              >
              <Button
                size="sm"
                variant="outline"
                disabled={busy || windows.checking}
                onclick={() =>
                  choice && selectProfile(choice.id, choice.name, 'newWindow')}
                >{tUi('vault.open.newWindow')}</Button
              >
            </div>
            <label class="flex items-center gap-2 text-xs">
              <input
                type="checkbox"
                bind:checked={rememberChoice}
                disabled={busy}
              />
              {tUi('vault.open.remember')}
            </label>
            <button
              type="button"
              class="text-xs underline"
              disabled={busy}
              onclick={() => {
                choice = null;
                rememberChoice = false;
              }}>{tUi('vault.open.cancel')}</button
            >
          </div>
        {/if}
        {#if windows.failed}
          <div class="space-y-1 px-2 py-1.5 text-sm" role="alert">
            <p>{tUi('vault.windows.failed')}</p>
            <button
              type="button"
              class="underline"
              disabled={windows.checking}
              onclick={() => refreshWindows()}
              >{tUi('vault.windows.retry')}</button
            >
          </div>
        {/if}
        {#each profilesState.profiles as profile (profile.id)}
          {#if renamingId === profile.id}
            <div class="flex items-center gap-1 p-1">
              <Input
                bind:ref={renameInput}
                bind:value={renameValue}
                class="h-7 text-sm"
                disabled={busy}
                onkeydown={onRenameKeydown}
              />
              <Button
                variant="default"
                size="sm"
                class="h-7"
                disabled={busy || renameValue.trim() === ''}
                onclick={submitRename}
              >
                {tUi('vault.rename.save')}
              </Button>
            </div>
          {:else}
            {@const active = profile.id === profilesState.active}
            {@const status =
              windows.view?.supervised && !active
                ? windowStatus(profile.id)
                : undefined}
            <div
              class="flex items-center rounded-sm hover:bg-accent hover:text-accent-foreground {rowMenu
                ?.profile.id === profile.id
                ? 'bg-accent text-accent-foreground'
                : ''}"
              role="presentation"
              oncontextmenu={(event) => openRowMenu(profile, event)}
              onpointerenter={(event) => {
                // Touch has no hover; a tap would only flash the card.
                if (event.pointerType !== 'touch')
                  showPreview(profile.id, event.currentTarget);
              }}
              onpointerleave={hidePreview}
              onpointerdown={hidePreview}
            >
              <button
                type="button"
                class="flex min-w-0 flex-1 items-center gap-2 px-2 py-1.5 text-left text-sm"
                disabled={busy || windows.checking || !windows.view}
                aria-current={active ? 'true' : undefined}
                aria-describedby={preview?.id === profile.id
                  ? previewId
                  : undefined}
                onfocus={(event) => {
                  // Keyboard focus only: a click's focus must not bring
                  // back the card the click dismissed.
                  const row = event.currentTarget.parentElement;
                  if (row && event.currentTarget.matches(':focus-visible'))
                    showPreview(profile.id, row, true);
                }}
                onblur={hidePreview}
                onclick={(event) =>
                  selectProfile(profile.id, profile.name, undefined, event)}
              >
                <VaultTile
                  id={profile.id}
                  name={profile.name}
                  color={profile.color}
                />
                <span class="min-w-0 flex-1 truncate">{profile.name}</span>
                {#if active}
                  <Check class="size-3.5 shrink-0 text-accent-brand" />
                {:else if status}
                  <span
                    class="shrink-0 rounded-full px-1.5 py-0.5 text-[11px] font-medium leading-none {STATUS_BADGE[
                      status
                    ]}"
                  >
                    {tUi(`vault.windows.${status}`)}
                  </span>
                {/if}
              </button>
              <button
                type="button"
                class="mr-1 shrink-0 rounded-sm p-1 text-muted-foreground hover:text-foreground"
                aria-label={`${tUi('vault.actions')}: ${profile.name}`}
                aria-haspopup="menu"
                aria-expanded={rowMenu?.profile.id === profile.id}
                disabled={busy}
                onclick={(event) => openRowMenu(profile, event)}
              >
                <Ellipsis class="size-3.5" />
              </button>
            </div>
          {/if}
        {/each}
      </div>

      <div class="border-t border-border p-1">
        {#if creating}
          <div class="flex items-center gap-1 p-1">
            <Input
              bind:ref={createInput}
              bind:value={newName}
              placeholder={tUi('vault.create.placeholder')}
              class="h-7 text-sm"
              disabled={busy}
              onkeydown={onCreateKeydown}
            />
            <Button
              variant="default"
              size="sm"
              class="h-7"
              disabled={busy ||
                windows.checking ||
                !windows.view ||
                newName.trim() === ''}
              onclick={submitCreate}
            >
              {tUi('vault.create.button')}
            </Button>
          </div>
        {:else}
          <button
            type="button"
            class="flex w-full items-center gap-2 rounded-sm px-2 py-1.5 text-left text-sm hover:bg-accent hover:text-accent-foreground"
            disabled={busy || windows.checking || !windows.view}
            onclick={startCreate}
          >
            <Plus class="size-4 shrink-0" />
            <span>{tUi('vault.create')}</span>
          </button>
        {/if}
      </div>
    </div>
  {/if}

  {#if open && preview}
    {@const previewed = preview.id}
    {@const profile = profilesState.profiles.find(
      (entry) => entry.id === previewed
    )}
    {#if profile}
      <VaultPreviewCard
        id={previewId}
        anchor={preview.anchor}
        {profile}
        summary={profile.id === profilesState.active
          ? currentVaultSummary()
          : summaries[profile.id]}
      />
    {/if}
  {/if}

  {#if rowMenu}
    <ContextMenu
      x={rowMenu.x}
      y={rowMenu.y}
      items={rowMenuItems(rowMenu.profile)}
      ignoreEl={rowMenu.trigger}
      onClose={() => (rowMenu = null)}
    />
  {/if}
</div>
