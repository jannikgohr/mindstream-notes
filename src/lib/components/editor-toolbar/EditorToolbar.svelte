<script lang="ts">
  /**
   * Icons-only toolbar surface shared by desktop and mobile. Renders only
   * the buttons row plus its menus — chrome (border, rounded card, shadow)
   * is the caller's job so the same component drops into a top-anchored
   * desktop bar and a centered mobile floating pill without forking.
   *
   * Overflow strategy:
   *   - A hidden "measurer" container holds an *exact replica* of every
   *     button — same ToolbarButton, same props, same icons — so
   *     offsetWidth reads match the visible bar to the pixel. We never
   *     measure the visible bar itself, which keeps collapsing items from
   *     feeding back into the cutoff calculation.
   *   - A ResizeObserver on the visible container drives `visibleCount`.
   *     Anything past the cutoff is swept into a "More" popover, which
   *     uses section headers to keep groups visually intact.
   *
   * `menuPlacement` decides whether group dropdowns open below the triggers
   * (desktop, toolbar at top) or above (mobile, toolbar at bottom).
   */

  import { onMount } from 'svelte';
  import { useNavOverlay } from '$lib/mobile/state.svelte';
  import type { Crepe } from '@milkdown/crepe';
  import { listenerCtx } from '@milkdown/kit/plugin/listener';
  import { ChevronDown, MoreHorizontal } from '@lucide/svelte';
  import { ToolbarButton } from '$lib/components/ui/toolbar';
  import { cn } from '$lib/utils';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { getSettingValue } from '$lib/settings/store.svelte';
  import { commandById } from '$lib/hotkeys/catalogue';
  import { emitCommand } from '$lib/hotkeys/bus.svelte';
  import { ariaKeyShortcut, displayBinding } from '$lib/hotkeys/format';
  import { getBinding } from '$lib/hotkeys/store.svelte';
  import {
    TOOLBAR_ITEMS,
    type ToolbarItem,
    type ToolbarLeaf,
    type ToolbarGroup
  } from './commands';
  import type { SourceHistoryState } from '$lib/editor/source/source-actions';
  import ToolbarMenu, { type MenuEntry } from './ToolbarMenu.svelte';

  interface Props {
    crepe: Crepe | null;
    /**
     * Which editor surface the buttons act on. When `'source'` the note is
     * showing raw markdown: commands route through the bus to the source
     * editor's text transforms (nothing to change here), but the ProseMirror
     * mark active-state is meaningless, so we skip computing it and never fall
     * back to `crepe.editor.action` (which would mutate the hidden WYSIWYG doc).
     */
    activeSurface?: 'wysiwyg' | 'source';
    /**
     * Undo/redo availability of the source editor, which keeps its own
     * history. Read only while `activeSurface` is `'source'`; without it the
     * history buttons stay enabled there.
     */
    sourceHistory?: SourceHistoryState | null;
    menuPlacement?: 'top' | 'bottom';
    /** Extra classes merged onto the outer bar (e.g. the desktop variant
     *  adds `border-b border-border bg-background`; the mobile variant
     *  adds the rounded-full pill chrome). */
    class?: string;
    /**
     * When true, the toolbar sizes to its natural content width (capped at
     * 100% of parent) via an inline `width` style computed from the
     * measurer. Required when the parent uses shrink-to-fit (e.g. a
     * centered floating pill on mobile) — without it the pill collapses
     * to a single button width because of the classic
     * shrink-to-fit + w-full child circular-sizing trap, and the overflow
     * logic then enters a feedback loop with itself.
     *
     * Desktop leaves this off and relies on `align-items: stretch` from
     * its flex column parent to provide a stable width.
     */
    fitContent?: boolean;
    /**
     * Drop the visible bar's vertical padding so total height matches the
     * button height (36px) instead of button + 2·py-1 (44px). Desktop sets
     * this so the toolbar lines up with the rest of the 36px UI controls.
     * Mobile leaves it off so the floating pill keeps a little breathing
     * room around the buttons.
     */
    dense?: boolean;
  }
  let {
    crepe,
    activeSurface = 'wysiwyg',
    sourceHistory = null,
    menuPlacement = 'bottom',
    class: className = '',
    fitContent = false,
    dense = false
  }: Props = $props();

  /**
   * Toolbar catalogue filtered by per-item `gate` settings. A leaf with
   * `gate: 'editor.math'` only renders when that setting is truthy; a
   * group whose every item is gated off (or whose own `gate` is off)
   * disappears entirely.
   *
   * Read inside `$derived` so flipping a gate in the settings dialog
   * adds/removes the button live — no editor remount needed (which the
   * slash-menu items DO need, since Crepe bakes those at construct
   * time). Everything else in this component (measurer, overflow,
   * "More" popover) reads from `visibleItems` instead of TOOLBAR_ITEMS
   * so widths and the visible row stay in lockstep.
   */
  const visibleItems = $derived.by<ToolbarItem[]>(() => {
    const result: ToolbarItem[] = [];
    for (const item of TOOLBAR_ITEMS) {
      if (item.gate && !getSettingValue(item.gate)) continue;
      if (item.kind === 'group') {
        const items = item.items.filter(
          (leaf) => !leaf.gate || getSettingValue(leaf.gate)
        );
        if (items.length === 0) continue;
        result.push({ ...item, items });
      } else {
        result.push(item);
      }
    }
    return result;
  });

  let visibleEl: HTMLDivElement | null = $state(null);
  let measureEl: HTMLDivElement | null = $state(null);
  let itemWidths = $state<number[]>([]);
  /** Content-box width of the visible bar (excludes its px-1 padding) —
   *  i.e. the actual horizontal space available for buttons + gaps.
   *  Kept consistent with `ResizeObserver.contentRect.width`, which is
   *  also content-box; previously we mixed `clientWidth` (padding-box)
   *  at init with `contentRect.width` afterwards and that 8px discrepancy
   *  was enough to push the last button into "More" when everything
   *  should have fit. */
  let containerWidth = $state(0);
  let moreButtonWidth = $state(40);
  /** Horizontal chrome the caller wrapped around the toolbar — border +
   *  padding on the outer element. Read from computed style at mount so
   *  we don't hard-code "mobile pill has 1px border" into this component.
   *  Without accounting for this, the last button gets pushed into "More"
   *  by exactly the border width even when content would fit. */
  let outerChromeX = $state(0);

  /** Total horizontal padding of the visible bar (Tailwind `px-1` ⇒
   *  0.25rem each side ⇒ 8px). Used only to translate `clientWidth` into
   *  content-box width at init time. */
  const VISIBLE_BAR_PADDING_X = 8;

  let openGroupId = $state<string | null>(null);
  useNavOverlay(
    () => openGroupId !== null || moreOpen,
    () => closeMenus()
  );
  let moreOpen = $state(false);
  let openTriggerEl = $state<HTMLElement | null>(null);

  /**
   * Tooltip text for a leaf: label, plus the user's current hotkey
   * binding in parentheses when one is bound. `getBinding` reads from
   * the `hotkeys.bindings` $state map (per-key reactive), so the
   * tooltip live-refreshes the instant the user rebinds in the
   * settings panel — no editor remount required, no global tracking
   * dependency on the whole values map. Items without a `hotkeyId`
   * (image, table, math, mermaid) just get the label.
   */
  function leafTitle(item: ToolbarLeaf): string {
    const label = tUi(item.labelKey);
    if (!item.hotkeyId) return label;
    const shortcut = displayBinding(getBinding(item.hotkeyId));
    return shortcut ? `${label} (${shortcut})` : label;
  }

  /**
   * Screen-reader form of the shortcut for the same button. ARIA's
   * `aria-keyshortcuts` attribute is a parallel surface to the
   * sighted `title` — NVDA / JAWS / VoiceOver announce it alongside
   * the accessible name ("Bold, Control B"). Returns the empty
   * string for unset / unmapped items so we can drop the attribute
   * entirely rather than ship `aria-keyshortcuts=""`, which some
   * screen readers announce as "no shortcut".
   */
  function leafAriaShortcut(item: ToolbarLeaf): string {
    if (!item.hotkeyId) return '';
    return ariaKeyShortcut(getBinding(item.hotkeyId));
  }

  function invokeLeaf(item: ToolbarLeaf) {
    if (!crepe || !leafEnabled(item)) return;
    // Route through the command bus when this button corresponds to a
    // catalogued hotkey id. Two reasons:
    //
    //   1. Keyboard and pointer both dispatch the SAME way, so a future
    //      change to the listener (e.g. wrapping every command in a
    //      transaction tag) doesn't require updating the toolbar.
    //   2. The bus is the contract any future non-keyboard caller will
    //      use (command palette, tray menu). Exercising it on every
    //      click means a regression there is caught the moment someone
    //      opens a note, not eventually by whoever lands the palette.
    //
    // Falls back to calling the action directly when the bus path
    // can't satisfy the request:
    //   - item has no `hotkeyId` (image, table, math, mermaid — no
    //     keyboard equivalent, so the bus has nothing to route);
    //   - the id isn't in the catalogue (drift — log and proceed);
    //   - `emitCommand` returns false (no active markdown listener,
    //     which is unlikely when a toolbar BELONGING to this editor
    //     is on screen — but defend the keystroke-equivalent against
    //     "didn't do anything when I clicked" anyway).
    let handled = false;
    if (item.hotkeyId) {
      const cmd = commandById(item.hotkeyId);
      if (cmd) handled = emitCommand(cmd);
      else
        console.warn(
          '[EditorToolbar] hotkey id not in catalogue',
          item.hotkeyId
        );
    }
    // Never run the ProseMirror action directly while the source surface is
    // active — the bus already routed (or intentionally dropped) the command
    // for the raw-markdown editor; falling back here would mutate the hidden
    // WYSIWYG doc out from under the user.
    if (!handled && activeSurface !== 'source')
      crepe.editor.action(item.action);
    // Recompute manually as well as via the listener. Mark toggles on an
    // empty selection only mutate `state.storedMarks` — doc and selection
    // are unchanged — so neither selectionUpdated nor updated would fire,
    // and the button visual would stay one click behind without this.
    recomputeButtonState();
  }

  /**
   * Active-state map keyed by item id. Bold/Italic populate this so their
   * icons render in the "toggled" (secondary) variant whenever the mark is
   * either present in the selection or queued in storedMarks for the next
   * typed character. Items without an `isActive` predicate stay absent
   * from the map and render in their normal state.
   */
  let activeMap = $state<Record<string, boolean>>({});

  /**
   * Enabled-state map keyed by leaf id, filled from each leaf's `isEnabled`
   * predicate. Only a literal `false` disables: leaves without a predicate
   * stay absent and render enabled, as does everything before the first
   * recompute.
   */
  let enabledMap = $state<Record<string, boolean>>({});

  function recomputeButtonState() {
    if (!crepe) return;
    // Source surface: ProseMirror marks and history don't reflect the
    // raw-text editor, so there's no meaningful state to read from it.
    // `leafEnabled` answers from `sourceHistory` there instead.
    if (activeSurface === 'source') {
      activeMap = {};
      enabledMap = {};
      return;
    }
    crepe.editor.action((ctx) => {
      const nextActive: Record<string, boolean> = {};
      const nextEnabled: Record<string, boolean> = {};
      const visit = (leaf: ToolbarLeaf) => {
        if (leaf.isActive) {
          try {
            nextActive[leaf.id] = leaf.isActive(ctx);
          } catch {
            // Predicates may throw if the editor is mid-teardown; treat
            // an error as "inactive" rather than crashing the toolbar.
            nextActive[leaf.id] = false;
          }
        }
        if (leaf.isEnabled) {
          try {
            nextEnabled[leaf.id] = leaf.isEnabled(ctx);
          } catch {
            // Same teardown case. Fail open: a button that wrongly looks
            // enabled no-ops on click, one that wrongly looks disabled
            // locks the user out of a working command.
            nextEnabled[leaf.id] = true;
          }
        }
      };
      // Compute predicates only for items we'll actually render — no
      // point asking ProseMirror about a hidden Math button. Group items
      // count too: they render as menu rows. Reads the current value of
      // the derived (not subscribed) since this runs from editor event
      // callbacks, not inside an $effect.
      for (const item of visibleItems) {
        if (item.kind === 'leaf') visit(item);
        else item.items.forEach(visit);
      }
      activeMap = nextActive;
      enabledMap = nextEnabled;
    });
  }

  function leafEnabled(leaf: ToolbarLeaf): boolean {
    if (activeSurface === 'source') {
      if (!leaf.isEnabledInSource || !sourceHistory) return true;
      return leaf.isEnabledInSource(sourceHistory);
    }
    return enabledMap[leaf.id] !== false;
  }

  // Subscribe to editor lifecycle so the active state refreshes on every
  // selection move and doc change (cursor navigation, typing, remote
  // collab edits). The `cancelled` flag per-effect-run lets us neutralise
  // stale handlers if `crepe` ever swaps; the listener plugin offers no
  // unregister API, so we leave the handler in place and let it no-op.
  $effect(() => {
    if (!crepe) return;
    let cancelled = false;
    crepe.editor.action((ctx) => {
      if (cancelled) return;
      const manager = ctx.get(listenerCtx);
      const onChange = () => {
        if (!cancelled) recomputeButtonState();
      };
      manager.selectionUpdated(onChange);
      manager.updated(onChange);
    });
    recomputeButtonState();
    return () => {
      cancelled = true;
    };
  });

  // Recompute when the active surface flips (source clears the toggled state;
  // returning to WYSIWYG restores it) — the listener subscription above only
  // fires on editor transactions, which a surface switch isn't.
  $effect(() => {
    void activeSurface;
    recomputeButtonState();
  });

  function toggleGroup(item: ToolbarGroup, btn: HTMLElement | null) {
    if (!btn) return;
    if (openGroupId === item.id) {
      closeMenus();
      return;
    }
    moreOpen = false;
    openGroupId = item.id;
    openTriggerEl = btn;
  }
  function toggleMore(btn: HTMLElement | null) {
    if (!btn) return;
    if (moreOpen) {
      closeMenus();
      return;
    }
    openGroupId = null;
    moreOpen = true;
    openTriggerEl = btn;
  }
  function closeMenus() {
    openGroupId = null;
    moreOpen = false;
    openTriggerEl = null;
  }

  function readWidths() {
    if (!measureEl) return;
    const buttons = measureEl.querySelectorAll<HTMLElement>(
      '[data-toolbar-measure]'
    );
    itemWidths = Array.from(buttons).map((el) => el.offsetWidth);
    const more = measureEl.querySelector<HTMLElement>(
      '[data-toolbar-more-measure]'
    );
    if (more) moreButtonWidth = more.offsetWidth;
  }

  function readOuterChrome() {
    const outer = visibleEl?.parentElement;
    if (!outer) return;
    const cs = getComputedStyle(outer);
    outerChromeX =
      parseFloat(cs.borderLeftWidth || '0') +
      parseFloat(cs.borderRightWidth || '0') +
      parseFloat(cs.paddingLeft || '0') +
      parseFloat(cs.paddingRight || '0');
  }

  onMount(() => {
    readWidths();
    readOuterChrome();
    if (visibleEl) {
      // clientWidth is padding-box; subtract padding to match the
      // content-box value the ResizeObserver will report below.
      containerWidth = visibleEl.clientWidth - VISIBLE_BAR_PADDING_X;
      const ro = new ResizeObserver((entries) => {
        for (const entry of entries) {
          if (entry.target === visibleEl) {
            containerWidth = entry.contentRect.width;
          }
        }
      });
      ro.observe(visibleEl);
      return () => ro.disconnect();
    }
  });

  $effect(() => {
    // Re-measure whenever the filtered list changes length — flipping a
    // gate adds or removes a measurer button and we need offsetWidth
    // values for the new set before visibleCount can decide what fits.
    void visibleItems.length;
    readWidths();
  });

  const visibleCount = $derived.by(() => {
    if (!itemWidths.length || !containerWidth) return visibleItems.length;
    const gap = 2; // gap-0.5 = 0.125rem = 2px
    const totalAllItems =
      itemWidths.reduce((a, b) => a + b, 0) + gap * (itemWidths.length - 1);
    // containerWidth is already content-box (see VISIBLE_BAR_PADDING_X
    // comment above). Don't subtract padding again — that double-subtract
    // was the bug that pushed the last button into "More" prematurely.
    if (totalAllItems <= containerWidth) return visibleItems.length;
    const budget = containerWidth - moreButtonWidth - gap;
    let used = 0;
    for (let i = 0; i < itemWidths.length; i++) {
      const next = used + itemWidths[i] + (i > 0 ? gap : 0);
      if (next > budget) return i;
      used = next;
    }
    return itemWidths.length;
  });

  const overflowedItems = $derived(visibleItems.slice(visibleCount));
  const showMoreButton = $derived(visibleCount < visibleItems.length);

  /**
   * Width the toolbar *wants* if everything fit — sum of measured button
   * widths plus gaps and the row's px-1 padding. Calculated from the
   * measurer (which always renders every button), so it does NOT change
   * when visibleCount drops. That stability is what breaks the
   * "fewer buttons → smaller content → smaller pill → fewer buttons …"
   * feedback loop for `fitContent` parents.
   */
  const naturalContentWidth = $derived.by(() => {
    if (!itemWidths.length) return null;
    const gap = 2;
    const padding = 8;
    const sum = itemWidths.reduce((a, b) => a + b, 0);
    return sum + gap * Math.max(0, itemWidths.length - 1) + padding;
  });

  /**
   * Inline width style applied only in fitContent mode. We set the OUTER
   * width to `naturalContentWidth + outerChromeX` so that after the
   * caller's chrome (border/padding) consumes its share, the inner
   * visible bar's content-box is exactly `naturalContentWidth − padding`
   * = sum + gaps — i.e. buttons fit. Without the chrome term the
   * visible bar comes up 2+ px short and overflows by exactly that
   * little, pushing the last button into "More" even with space.
   *
   * Combined with `max-width: 100%`, the browser computes
   * `min(natural+chrome, 100% of parent)`: content-sized when it fits,
   * clamped to parent width when it doesn't.
   */
  const fitStyle = $derived(
    fitContent && naturalContentWidth !== null
      ? `width: ${naturalContentWidth + outerChromeX}px; max-width: 100%;`
      : null
  );

  const openGroup = $derived.by<ToolbarGroup | null>(() => {
    if (!openGroupId) return null;
    // Look up in the *visible* list so that a gate flipping off while
    // the group's dropdown is open also tears the menu down — without
    // this the user could keep clicking items in a popover whose
    // trigger has just disappeared from the toolbar.
    const found = visibleItems.find((i) => i.id === openGroupId);
    return found?.kind === 'group' ? found : null;
  });

  function groupEntries(group: ToolbarGroup): MenuEntry[] {
    return group.items.map((leaf) => ({
      kind: 'item' as const,
      id: leaf.id,
      labelKey: leaf.labelKey,
      icon: leaf.icon,
      hotkeyId: leaf.hotkeyId,
      disabled: !leafEnabled(leaf),
      onSelect: () => invokeLeaf(leaf)
    }));
  }

  function moreEntries(items: ToolbarItem[]): MenuEntry[] {
    const out: MenuEntry[] = [];
    for (const item of items) {
      if (item.kind === 'leaf') {
        out.push({
          kind: 'item',
          id: item.id,
          labelKey: item.labelKey,
          icon: item.icon,
          hotkeyId: item.hotkeyId,
          disabled: !leafEnabled(item),
          onSelect: () => invokeLeaf(item)
        });
      } else {
        out.push({
          kind: 'section',
          id: `section-${item.id}`,
          labelKey: item.labelKey
        });
        for (const leaf of item.items) {
          out.push({
            kind: 'item',
            id: `${item.id}-${leaf.id}`,
            labelKey: leaf.labelKey,
            icon: leaf.icon,
            hotkeyId: leaf.hotkeyId,
            disabled: !leafEnabled(leaf),
            onSelect: () => invokeLeaf(leaf)
          });
        }
      }
    }
    return out;
  }
</script>

<!--
  No `w-full` here on purpose: desktop relies on `align-items: stretch`
  from its flex column parent (the default) to fill width, mobile sets
  an explicit pixel width via `fitStyle` to break the shrink-to-fit
  feedback loop. Adding `w-full` re-introduces that loop on mobile and
  causes the pill to collapse to a single button.
-->
<div
  class={cn('relative', className)}
  style={fitStyle ?? undefined}
  role="toolbar"
  aria-label={tUi('editor.toolbar.label')}
>
  <div
    bind:this={visibleEl}
    class={cn(
      'flex items-center gap-0.5 overflow-hidden px-1',
      dense ? 'py-0' : 'py-1'
    )}
  >
    {#each visibleItems.slice(0, visibleCount) as item (item.id)}
      {#if item.kind === 'leaf'}
        {@const Icon = item.icon}
        {@const isActive = activeMap[item.id] === true}
        <ToolbarButton
          active={isActive}
          holdFocus
          disabled={!crepe}
          unavailable={!leafEnabled(item)}
          onclick={() => invokeLeaf(item)}
          aria-pressed={item.isActive ? isActive : undefined}
          title={leafTitle(item)}
          aria-label={tUi(item.labelKey)}
          aria-keyshortcuts={leafAriaShortcut(item) || undefined}
        >
          <Icon aria-hidden="true" />
        </ToolbarButton>
      {:else}
        {@const Icon = item.icon}
        {@const open = openGroupId === item.id}
        <ToolbarButton
          wide
          active={open}
          holdFocus
          disabled={!crepe}
          onclick={(e) => toggleGroup(item, e.currentTarget as HTMLElement)}
          aria-expanded={open}
          aria-haspopup="menu"
          title={tUi(item.labelKey)}
          aria-label={tUi(item.labelKey)}
        >
          <Icon aria-hidden="true" />
          <ChevronDown
            class="opacity-60 transition-transform {open ? 'rotate-180' : ''}"
            aria-hidden="true"
          />
        </ToolbarButton>
      {/if}
    {/each}

    {#if showMoreButton}
      <ToolbarButton
        active={moreOpen}
        holdFocus
        disabled={!crepe}
        onclick={(e) => toggleMore(e.currentTarget as HTMLElement)}
        aria-expanded={moreOpen}
        aria-haspopup="menu"
        title={tUi('editor.toolbar.more')}
        aria-label={tUi('editor.toolbar.more')}
      >
        <MoreHorizontal aria-hidden="true" />
      </ToolbarButton>
    {/if}
  </div>

  <!--
    Hidden measurer. Renders the *same* ToolbarButton + props the visible
    bar uses so offsetWidth matches what would render if everything fit.
    `invisible` keeps layout intact (offsetWidth still works); we tuck it
    off-screen left and clip the row at 0 height so it never paints
    anything visible even if a parent forgets overflow-hidden.
  -->
  <div
    bind:this={measureEl}
    aria-hidden="true"
    class="pointer-events-none invisible absolute -left-[9999px] top-0 flex h-0 items-center gap-0.5 overflow-hidden"
  >
    {#each visibleItems as item (item.id)}
      {#if item.kind === 'leaf'}
        {@const Icon = item.icon}
        <ToolbarButton tabindex={-1} data-toolbar-measure>
          <Icon aria-hidden="true" />
        </ToolbarButton>
      {:else}
        {@const Icon = item.icon}
        <ToolbarButton wide tabindex={-1} data-toolbar-measure>
          <Icon aria-hidden="true" />
          <ChevronDown aria-hidden="true" />
        </ToolbarButton>
      {/if}
    {/each}
    <ToolbarButton tabindex={-1} data-toolbar-more-measure>
      <MoreHorizontal aria-hidden="true" />
    </ToolbarButton>
  </div>

  {#if openGroup && openTriggerEl}
    <ToolbarMenu
      trigger={openTriggerEl}
      placement={menuPlacement}
      entries={groupEntries(openGroup)}
      onClose={closeMenus}
    />
  {:else if moreOpen && openTriggerEl}
    <ToolbarMenu
      trigger={openTriggerEl}
      placement={menuPlacement}
      entries={moreEntries(overflowedItems)}
      onClose={closeMenus}
    />
  {/if}
</div>
