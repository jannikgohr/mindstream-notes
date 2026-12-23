<script lang="ts">
  /**
   * Lightweight floating context menu. Positioned where the user right-clicked
   * (or near a triggering element). Closes on outside click, escape, or after
   * any item is invoked.
   *
   * Designed to be the only context menu in the app — the global webview
   * default is suppressed in step 3.
   */
  import { useNavOverlay } from '$lib/mobile/state.svelte';
  import { onMount, tick, untrack } from 'svelte';
  import { ChevronRight, Square, SquareCheck } from '@lucide/svelte';
  import { getSettingValue } from '$lib/settings/store.svelte';
  import PluginIcon from '$lib/plugins/PluginIcon.svelte';
  import { noteKindIcon } from './note-kind-icon';
  import { menuItemForShortcut } from './context-menu-shortcuts';
  import {
    isAimingAtSubmenu,
    SUBMENU_AIM_DELAY_MS,
    type AimPoint
  } from './submenu-aim';
  import { hasSubmenu, type MenuItem } from './context-menu-types';
  import {
    MENU_INSET,
    placeMenu,
    placeSubmenu,
    type Placement,
    type Size
  } from './menu-placement';

  interface Props {
    /** Cursor X / Y in client coords (e.g. event.clientX). */
    x: number;
    y: number;
    items: (MenuItem | 'separator')[];
    /**
     * Element that opened the menu. Clicks inside this element are
     * ignored by the click-away handler so the trigger button can
     * implement "tap again to close" — otherwise pointerdown closes
     * the menu and the subsequent click immediately reopens it.
     */
    ignoreEl?: HTMLElement | null;
    /** App-wide menus sit above editors; editor-local menus stay below
     * top-level app popovers and dialogs. */
    layer?: 'app' | 'editor' | 'overlay';
    /** `above` treats `y` as the menu's bottom edge, for triggers near the
     * bottom of the screen. */
    placement?: 'below' | 'above';
    onClose: () => void;
  }

  let {
    x,
    y,
    items,
    ignoreEl,
    layer = 'app',
    placement = 'below',
    onClose
  }: Props = $props();
  useNavOverlay(
    () => true,
    () => onClose()
  );
  const uid = $props.id();
  let menuEl: HTMLDivElement | null = $state(null);
  let activeSubmenu = $state<number | null>(null);
  let submenuEl: HTMLDivElement | null = $state(null);
  const submenuItems = $derived.by(() => {
    const item = activeSubmenu === null ? null : items[activeSubmenu];
    if (!item || item === 'separator') return [];
    // Like the rest of the menu, the list stays as it was when it opened.
    return untrack(() => item.buildChildren?.() ?? item.children ?? []);
  });
  // Recent pointer positions; the oldest is the safe triangle's apex.
  let pointerTrail: AimPoint[] = [];
  // A sibling the pointer crossed while aiming at the open submenu. It takes
  // over once the pointer leaves the triangle or rests.
  let pendingSubmenu: { index: number | null } | null = null;
  let aimTimer: ReturnType<typeof setTimeout> | null = null;
  const layerClass = $derived(
    layer === 'editor' ? 'z-[250]' : layer === 'overlay' ? 'z-[450]' : 'z-350'
  );
  const showIcons = $derived(
    getSettingValue('appearance.contextMenuIcons') !== false
  );

  onMount(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        onClose();
        return;
      }
      if (e.repeat || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return;
      const item = menuItemForShortcut(items, e.key);
      if (!item) return;
      e.preventDefault();
      e.stopPropagation();
      invoke(item);
    };
    // pointerdown unifies mouse + touch — some mobile webviews (notably
    // iOS Safari and older Android variants) skip synthesized mousedown
    // events on non-interactive targets, which would otherwise leave
    // the menu stuck open after a tap on empty space.
    const onClickAway = (e: PointerEvent) => {
      const target = e.target as Node;
      if (!menuEl) return;
      if (menuEl.contains(target)) return;
      if (ignoreEl && ignoreEl.contains(target)) return;
      onClose();
    };
    window.addEventListener('keydown', onKey);
    window.addEventListener('pointermove', onPointerMove);
    window.addEventListener('resize', onResize);
    // Defer one tick so the click that opened us doesn't immediately close us.
    queueMicrotask(() => window.addEventListener('pointerdown', onClickAway));
    return () => {
      window.removeEventListener('keydown', onKey);
      window.removeEventListener('pointerdown', onClickAway);
      window.removeEventListener('pointermove', onPointerMove);
      window.removeEventListener('resize', onResize);
      clearAim();
    };
  });

  function onResize() {
    void layout();
  }

  function clearAim() {
    if (aimTimer) clearTimeout(aimTimer);
    aimTimer = null;
    pendingSubmenu = null;
  }

  function aimingAtSubmenu(): boolean {
    if (!flyout || !submenuEl || pointerTrail.length < 2) return false;
    return isAimingAtSubmenu(
      pointerTrail[0],
      pointerTrail[pointerTrail.length - 1],
      submenuEl.getBoundingClientRect(),
      submenuOpensLeft
    );
  }

  function armAim(index: number | null) {
    pendingSubmenu = { index };
    if (aimTimer) clearTimeout(aimTimer);
    aimTimer = setTimeout(commitPendingSubmenu, SUBMENU_AIM_DELAY_MS);
  }

  function commitPendingSubmenu() {
    const pending = pendingSubmenu;
    clearAim();
    if (pending) activeSubmenu = pending.index;
  }

  function recordPointer(event: PointerEvent) {
    const point = { x: event.clientX, y: event.clientY };
    pointerTrail = [...pointerTrail.slice(-3), point];
  }

  function onPointerMove(event: PointerEvent) {
    recordPointer(event);
    if (!pendingSubmenu) return;
    // Made it into the submenu: it stays.
    if (submenuEl?.contains(event.target as Node)) {
      clearAim();
      return;
    }
    // Still reaching for the submenu: keep it open a little longer.
    if (aimingAtSubmenu()) armAim(pendingSubmenu.index);
    else commitPendingSubmenu();
  }

  function hoverItem(event: PointerEvent, index: number, item: MenuItem) {
    // Boundary events fire before the pointermove that caused them.
    recordPointer(event);
    const next = hasSubmenu(item) ? index : null;
    if (next === activeSubmenu) {
      clearAim();
      return;
    }
    // A tap jumps straight to its target; only mouse and pen travel across
    // siblings on the way to a submenu.
    if (
      event.pointerType !== 'touch' &&
      activeSubmenu !== null &&
      aimingAtSubmenu()
    ) {
      armAim(next);
      return;
    }
    clearAim();
    activeSubmenu = next;
  }

  // Every menu box is placed by its rendered size: the root menu at the
  // pointer, a submenu beside its row, or inline when neither side has room.
  // A box taller than the window scrolls.
  let viewport = $state<Size>({ width: 0, height: 0 });
  let rootPlace = $state<Placement>(untrack(() => ({ left: x, top: y })));
  // null while the submenu is measured off-screen.
  let submenuPlace = $state<
    (Placement & { opensLeft: boolean }) | 'inline' | null
  >(null);
  const submenuInline = $derived(submenuPlace === 'inline');
  const flyout = $derived(submenuPlace === 'inline' ? null : submenuPlace);
  const submenuOpensLeft = $derived(flyout?.opensLeft ?? false);
  const boxLimit = $derived(
    viewport.width
      ? `max-width: ${viewport.width - 2 * MENU_INSET}px; max-height: ${viewport.height - 2 * MENU_INSET}px;`
      : ''
  );

  function placeRoot() {
    if (!menuEl) return;
    rootPlace = placeMenu(
      { x, y },
      { width: menuEl.offsetWidth, height: menuEl.offsetHeight },
      viewport,
      placement
    );
  }

  function placeFlyout() {
    const el = submenuEl;
    const row = el?.parentElement;
    if (!el || !row) return;
    submenuPlace = placeSubmenu(
      row.getBoundingClientRect(),
      { width: el.offsetWidth, height: el.offsetHeight },
      viewport
    );
  }

  let layoutRun = 0;
  async function layout() {
    const run = ++layoutRun;
    viewport = { width: window.innerWidth, height: window.innerHeight };
    submenuPlace = null;
    await tick();
    if (run !== layoutRun) return;
    placeRoot();
    await tick();
    if (run !== layoutRun) return;
    placeFlyout();
    if (submenuPlace !== 'inline') return;
    await tick();
    if (run !== layoutRun) return;
    placeRoot();
    submenuEl?.scrollIntoView?.({ block: 'nearest' });
  }

  $effect(() => {
    void items;
    void activeSubmenu;
    void x;
    void y;
    void placement;
    void layout();
  });

  function invoke(item: MenuItem) {
    if (item.disabled) return;
    if (hasSubmenu(item)) return;
    item.onSelect?.();
    if (item.checked === undefined) onClose();
  }
</script>

<div
  bind:this={menuEl}
  role="menu"
  class="fixed {layerClass} w-max min-w-[min(200px,calc(100vw-16px))] overflow-y-auto rounded-md border border-border bg-popover py-1 text-sm text-popover-foreground shadow-lg"
  style="left: {rootPlace.left}px; top: {rootPlace.top}px; {boxLimit}"
  onscroll={() => {
    // A flyout would stay put while its row scrolls away.
    if (!flyout) return;
    clearAim();
    activeSubmenu = null;
  }}
>
  {#each items as item, i (i)}
    {#if item === 'separator'}
      <div class="my-1 h-px bg-border"></div>
    {:else}
      {@const Icon = showIcons ? (item.icon ?? null) : null}
      {@const KindIcon =
        showIcons && item.noteKind ? noteKindIcon(item.noteKind) : null}
      <div
        role="none"
        class="relative"
        onpointerenter={(event) => hoverItem(event, i, item)}
      >
        <button
          type="button"
          role="menuitem"
          aria-haspopup={hasSubmenu(item) ? 'menu' : undefined}
          aria-expanded={hasSubmenu(item) ? activeSubmenu === i : undefined}
          disabled={item.disabled}
          class="flex w-full items-center justify-between gap-4 px-3 py-1.5 text-left transition-colors hover:bg-accent hover:text-accent-foreground disabled:cursor-not-allowed disabled:opacity-50 {activeSubmenu ===
          i
            ? 'bg-accent text-accent-foreground'
            : ''} {item.destructive
            ? 'text-destructive hover:bg-destructive/10 hover:text-destructive'
            : ''}"
          onclick={() => {
            // A parent item always OPENS its submenu — never toggles it shut.
            // pointerenter and focus already set `activeSubmenu = i`, so a
            // toggle here would close the submenu that a preceding focus/hover
            // just opened (the exact ordering is event-timing dependent), which
            // silently loses the click. Closing is owned by pointerenter on a
            // sibling and the outside-click dismiss, so a click that reaches a
            // parent deterministically leaves its submenu open.
            if (hasSubmenu(item)) activeSubmenu = i;
            else invoke(item);
          }}
          onfocus={() => {
            clearAim();
            activeSubmenu = hasSubmenu(item) ? i : null;
          }}
        >
          <span class="flex min-w-0 items-center gap-2">
            {#if showIcons && item.pluginIcon}
              <PluginIcon
                pluginId={item.pluginIcon.pluginId}
                file={item.pluginIcon.file}
                class="size-4 text-current"
              />
            {:else if KindIcon}
              <KindIcon class="size-4 shrink-0 text-current" />
            {:else if Icon}
              <Icon class="size-4 shrink-0 text-current" />
            {/if}
            <span class="truncate">{item.label}</span>
          </span>
          {#if hasSubmenu(item)}
            <ChevronRight class="size-4 text-current" aria-hidden="true" />
          {:else if item.shortcut}
            <span class="text-xs text-current">{item.shortcut}</span>
          {/if}
        </button>
        {#if hasSubmenu(item) && activeSubmenu === i}
          <div
            bind:this={submenuEl}
            role="menu"
            class={submenuInline
              ? 'pl-6'
              : `fixed ${layerClass} w-max min-w-[min(200px,calc(100vw-16px))] overflow-y-auto rounded-md border border-border bg-popover py-1 text-sm text-popover-foreground shadow-lg ${
                  flyout ? '' : 'invisible'
                }`}
            style={submenuInline
              ? undefined
              : `left: ${flyout?.left ?? 0}px; top: ${flyout?.top ?? 0}px; ${boxLimit}`}
          >
            {#each submenuItems as child, childIndex (child.id ?? child.label ?? childIndex)}
              {@const ChildIcon = showIcons ? (child.icon ?? null) : null}
              {@const ChildKindIcon =
                showIcons && child.noteKind
                  ? noteKindIcon(child.noteKind)
                  : null}
              <button
                type="button"
                role={child.checked === undefined
                  ? 'menuitem'
                  : 'menuitemcheckbox'}
                aria-checked={child.checked}
                disabled={child.disabled}
                aria-label={child.hint ? child.label : undefined}
                aria-describedby={child.hint
                  ? `${uid}-hint-${childIndex}`
                  : undefined}
                class="flex w-full items-center justify-between gap-4 px-3 py-1.5 text-left transition-colors hover:bg-accent hover:text-accent-foreground disabled:cursor-not-allowed {child.hint
                  ? ''
                  : 'disabled:opacity-50'} {child.destructive
                  ? 'text-destructive hover:bg-destructive/10 hover:text-destructive'
                  : ''}"
                onclick={() => invoke(child)}
              >
                <span class="flex min-w-0 items-center gap-2">
                  {#if showIcons && child.pluginIcon}
                    <PluginIcon
                      pluginId={child.pluginIcon.pluginId}
                      file={child.pluginIcon.file}
                      class="size-4 text-current"
                    />
                  {:else if ChildKindIcon}
                    <ChildKindIcon class="size-4 shrink-0 text-current" />
                  {:else if ChildIcon}
                    <ChildIcon class="size-4 shrink-0 text-current" />
                  {/if}
                  {#if child.hint}
                    <span class="flex min-w-0 flex-col">
                      <span
                        class="truncate {child.disabled ? 'opacity-50' : ''}"
                        >{child.label}</span
                      >
                      <span
                        id="{uid}-hint-{childIndex}"
                        class="truncate text-xs text-muted-foreground"
                        >{child.hint}</span
                      >
                    </span>
                  {:else}
                    <span class="truncate">{child.label}</span>
                  {/if}
                </span>
                {#if child.checked !== undefined}
                  {@const Box = child.checked ? SquareCheck : Square}
                  <Box class="size-4 shrink-0 text-current" />
                {:else if child.shortcut}
                  <span class="text-xs text-current">{child.shortcut}</span>
                {/if}
              </button>
            {/each}
          </div>
        {/if}
      </div>
    {/if}
  {/each}
</div>
