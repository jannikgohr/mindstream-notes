<script lang="ts">
  import { pluginToolbarButtonIsVisible } from '$lib/plugins/toolbar-visibility.svelte';
  import { onMount, untrack } from 'svelte';
  import { Popover, Portal } from 'bits-ui';
  import {
    ChevronRight,
    ChevronDown,
    Feather,
    FilePlus2,
    FileUp,
    FolderPlus,
    GripVertical,
    PencilRuler,
    RotateCcw,
    Settings2,
    SquareKanban
  } from '@lucide/svelte';
  import { Button } from '$lib/components/ui/button';
  import PluginIcon from '$lib/plugins/PluginIcon.svelte';
  import NoteKindIcon from './NoteKindIcon.svelte';
  import {
    pluginButtonEffect,
    runPluginEffect,
    type RunEffectOptions
  } from '$lib/plugins/effects';
  import { closePluginMenu } from '$lib/plugins/plugin-menu.svelte';
  import { resolvePluginString } from '$lib/plugins/plugin-i18n';
  import {
    pluginTemplateEntries,
    pluginTemplateNoteKind
  } from '$lib/plugins/menu';
  import type { PluginToolbarButtonRef } from '$lib/plugins/registry.svelte';
  import type { PluginEffect, PluginToolbarButton } from '$lib/plugins/types';
  import { noteTypeEnabled } from '$lib/notes/note-types';
  import { tUi, type UiKey } from '$lib/settings/i18n.svelte';
  import { settingsDialog } from '$lib/settings/store.svelte';
  import { isTauri } from '$lib/api/core';
  import { nativeDeviceUi } from '$lib/native-device-ui.svelte';
  import {
    CORE_FILE_TREE_ACTION_IDS,
    DEFAULT_FILE_TREE_TOOLBAR_PREFERENCES,
    FILE_TREE_TOOLBAR_MIN_PX,
    fileTreeToolbarCapacity,
    loadFileTreeToolbarPreferences,
    moveFileTreeToolbarAction,
    normalizeFileTreeToolbarPreferences,
    saveFileTreeToolbarPreferences,
    FILE_TREE_MAIN_ACTION_CLASS,
    type CoreFileTreeActionId,
    type FileTreeToolbarPreferences
  } from './file-tree-toolbar-preferences';

  interface Props {
    pluginButtons?: PluginToolbarButtonRef[];
    onCreate: (action: CoreFileTreeActionId) => void;
    onCreateFromTemplate: (pluginId: string, templateId: string) => void;
    /**
     * Offer only the built-in note types: no folder, plugin templates or
     * plugin buttons. The Favourites view lists notes alone, and favourites
     * what it creates, which none of those are. The saved
     * order is untouched; a hidden main action hands the wide button to the
     * next one.
     */
    notesOnly?: boolean;
  }

  type CoreAction = {
    id: CoreFileTreeActionId;
    type: 'core';
    labelKey: UiKey;
  };

  type PluginAction = {
    id: string;
    type: 'plugin';
    label: string;
    pluginId: string;
    button: PluginToolbarButton;
  };

  type TemplateAction = {
    id: string;
    type: 'template';
    label: string;
    pluginId: string;
    templateId: string;
  };

  type CreateAction = CoreAction | TemplateAction | PluginAction;
  type DropContainer = 'top' | 'custom-toolbar' | 'custom-more';

  interface PointerDrag {
    id: string;
    pointerId: number;
    startX: number;
    startY: number;
    x: number;
    y: number;
    grabX: number;
    grabY: number;
    width: number;
    height: number;
    orientation: 'horizontal' | 'vertical';
    moved: boolean;
  }

  let {
    pluginButtons = [],
    onCreate,
    onCreateFromTemplate,
    notesOnly = false
  }: Props = $props();

  const coreActions: CoreAction[] = [
    { id: 'note', type: 'core', labelKey: 'fileTree.newNote' },
    { id: 'folder', type: 'core', labelKey: 'fileTree.newFolder' },
    { id: 'drawing', type: 'core', labelKey: 'fileTree.newDrawing' },
    { id: 'ink', type: 'core', labelKey: 'fileTree.newInk' },
    { id: 'kanban', type: 'core', labelKey: 'fileTree.newKanban' },
    { id: 'pdf', type: 'core', labelKey: 'fileTree.importPdf' }
  ];

  let root = $state<HTMLDivElement | null>(null);
  let mainLabelMeasure: HTMLSpanElement | null = null;
  let moreOpen = $state(false);
  let customizing = $state(false);
  let preferences = $state<FileTreeToolbarPreferences>({
    toolbar: [...DEFAULT_FILE_TREE_TOOLBAR_PREFERENCES.toolbar],
    more: [...DEFAULT_FILE_TREE_TOOLBAR_PREFERENCES.more]
  });
  let preferencesLoaded = $state(false);
  let visibleCapacity = $state(Number.POSITIVE_INFINITY);
  let pointerDrag = $state<PointerDrag | null>(null);
  let dropContainer = $state<DropContainer | null>(null);
  let dropSection = $state<keyof FileTreeToolbarPreferences | null>(null);
  let dropIndex = $state<number | null>(null);
  let dropBeforeId = $state<string | undefined>(undefined);
  let suppressClickId = $state<string | null>(null);
  let hoveredMenuActionId = $state<string | null>(null);
  let pluginEffects = $state<Record<string, PluginEffect | null>>({});

  const templateActions = $derived(
    pluginTemplateEntries().map(
      ({ pluginId, templateId, label }): TemplateAction => ({
        id: `plugin-template:${pluginId}:${templateId}`,
        type: 'template',
        label,
        pluginId,
        templateId
      })
    )
  );
  const pluginActions = $derived(
    pluginButtons.map(
      ({ pluginId, button }): PluginAction => ({
        id: `plugin:${pluginId}:${button.id}`,
        type: 'plugin',
        label: resolvePluginString(pluginId, button.labelKey ?? button.id),
        pluginId,
        button
      })
    )
  );

  const enabledCoreActions = $derived(
    coreActions.filter((action) => {
      if (action.id === 'folder') return !notesOnly;
      if (action.id === 'note') return true;
      const noteType = action.id === 'drawing' ? 'freeform' : action.id;
      return noteTypeEnabled(noteType);
    })
  );
  const actions = $derived<CreateAction[]>([
    ...enabledCoreActions,
    ...(notesOnly
      ? []
      : [
          ...templateActions,
          ...pluginActions.filter(({ pluginId, button }) =>
            pluginToolbarButtonIsVisible(pluginId, button)
          )
        ])
  ]);
  const availableIds = $derived([
    ...CORE_FILE_TREE_ACTION_IDS,
    ...templateActions.map((action) => action.id),
    ...pluginActions.map((action) => action.id)
  ]);
  const actionMap = $derived(
    new Map(actions.map((action) => [action.id, action]))
  );
  const configuredToolbarActions = $derived(
    preferences.toolbar
      .map((id) => actionMap.get(id))
      .filter((action): action is CreateAction => !!action)
  );
  // The first toolbar action is the wide, labelled main button: reordering
  // it is how people choose their default note type.
  const mainAction = $derived<CreateAction | undefined>(
    configuredToolbarActions[0]
  );
  const displayedToolbarActions = $derived(
    configuredToolbarActions.slice(0, visibleCapacity)
  );
  const configuredMoreActions = $derived(
    preferences.more
      .map((id) => actionMap.get(id))
      .filter((action): action is CreateAction => !!action)
  );
  // Only what the row has no room for, then More: never a button that is
  // already showing beside the menu.
  const menuActions = $derived([
    ...configuredToolbarActions.slice(displayedToolbarActions.length),
    ...configuredMoreActions
  ]);
  const draggedId = $derived(pointerDrag?.moved ? pointerDrag.id : null);
  const draggedAction = $derived(
    draggedId ? (actionMap.get(draggedId) ?? null) : null
  );
  const renderedTopActions = $derived(
    draggedId
      ? displayedToolbarActions.filter((action) => action.id !== draggedId)
      : displayedToolbarActions
  );
  const renderedCustomToolbarActions = $derived(
    draggedId
      ? configuredToolbarActions.filter((action) => action.id !== draggedId)
      : configuredToolbarActions
  );
  const renderedCustomMoreActions = $derived(
    draggedId
      ? configuredMoreActions.filter((action) => action.id !== draggedId)
      : configuredMoreActions
  );

  $effect(() => {
    const ids = availableIds;
    if (!preferencesLoaded) return;
    const current = untrack(() => preferences);
    const next = normalizeFileTreeToolbarPreferences(current, ids);
    if (JSON.stringify(next) !== JSON.stringify(current)) preferences = next;
  });

  $effect(() => {
    if (settingsDialog.open) {
      closeMenu();
      closePluginMenu();
    }
  });

  onMount(() => {
    preferences = loadFileTreeToolbarPreferences(availableIds);
    preferencesLoaded = true;

    const observer = new ResizeObserver(measureCapacity);
    if (root) observer.observe(root);
    if (mainLabelMeasure) observer.observe(mainLabelMeasure);
    return () => {
      observer.disconnect();
      cleanupPointerDrag();
    };
  });

  function measureCapacity() {
    if (!root) return;
    const mainLabelWidth = mainAction
      ? (mainLabelMeasure?.offsetWidth ?? 64) + 10
      : 0;
    visibleCapacity = fileTreeToolbarCapacity(
      root.clientWidth - mainLabelWidth - 4
    );
  }

  $effect(() => {
    void configuredToolbarActions;
    queueMicrotask(measureCapacity);
  });

  $effect(() => {
    void nativeDeviceUi.revision;
    // Also when plugins load after mount: the saved order may place them.
    if (preferencesLoaded && (!isTauri() || nativeDeviceUi.initialized)) {
      preferences = loadFileTreeToolbarPreferences(availableIds);
    }
  });

  function labelFor(action: CreateAction): string {
    return action.type === 'core' ? tUi(action.labelKey) : action.label;
  }

  async function resolvePluginEffect(
    action: PluginAction
  ): Promise<PluginEffect | null> {
    if (Object.hasOwn(pluginEffects, action.id)) {
      return pluginEffects[action.id];
    }
    const effect = await pluginButtonEffect(action.pluginId, action.button);
    pluginEffects = { ...pluginEffects, [action.id]: effect };
    return effect;
  }

  // A pick in a plugin submenu is a pick in this menu, so it closes too.
  const submenuOptions: RunEffectOptions = { onPick: () => closeMenu() };

  async function runPluginAction(
    action: PluginAction,
    anchor: HTMLElement,
    placement: 'toolbar' | 'submenu'
  ): Promise<boolean> {
    const effect = await resolvePluginEffect(action);
    if (!effect) return false;
    const rect = anchor.getBoundingClientRect();
    const isSubmenu = placement === 'submenu' && effect.effect === 'openMenu';
    if (isSubmenu) {
      await runPluginEffect(
        action.pluginId,
        effect,
        { x: rect.right + 4, y: rect.top - 4 },
        submenuOptions
      );
    } else {
      await runPluginEffect(action.pluginId, effect, {
        x: rect.left,
        y: rect.bottom + 4
      });
    }
    return isSubmenu;
  }

  async function handleMenuActionEnter(
    action: CreateAction,
    anchor: HTMLElement
  ) {
    hoveredMenuActionId = action.id;
    if (action.type !== 'plugin' || !action.button.opensMenu) {
      closePluginMenu();
      return;
    }
    const effect = await resolvePluginEffect(action);
    if (hoveredMenuActionId !== action.id) return;
    if (effect?.effect !== 'openMenu') {
      closePluginMenu();
      return;
    }
    const rect = anchor.getBoundingClientRect();
    await runPluginEffect(
      action.pluginId,
      effect,
      { x: rect.right + 4, y: rect.top - 4 },
      submenuOptions
    );
  }

  async function runAction(
    action: CreateAction,
    anchor: HTMLElement,
    placement: 'toolbar' | 'submenu' = 'toolbar'
  ) {
    if (suppressClickId === action.id) {
      suppressClickId = null;
      return;
    }
    if (action.type !== 'plugin') {
      closePluginMenu();
      if (action.type === 'core') onCreate(action.id);
      else onCreateFromTemplate(action.pluginId, action.templateId);
      moreOpen = false;
      return;
    }
    const keepOpen = await runPluginAction(action, anchor, placement);
    if (!keepOpen) moreOpen = false;
  }

  function persist(next: FileTreeToolbarPreferences) {
    preferences = normalizeFileTreeToolbarPreferences(next, availableIds);
    void saveFileTreeToolbarPreferences(preferences);
  }

  function resetPreferences() {
    persist(DEFAULT_FILE_TREE_TOOLBAR_PREFERENCES);
  }

  function startPointerDrag(
    event: PointerEvent,
    actionId: string,
    orientation: 'horizontal' | 'vertical'
  ) {
    if (event.button !== 0 || pointerDrag) return;
    if (orientation === 'vertical') event.preventDefault();
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
    pointerDrag = {
      id: actionId,
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      x: event.clientX,
      y: event.clientY,
      grabX: event.clientX - rect.left,
      grabY: event.clientY - rect.top,
      width: rect.width,
      height: rect.height,
      orientation,
      moved: false
    };
    window.addEventListener('pointermove', movePointerDrag, true);
    window.addEventListener('pointerup', finishPointerDrag, true);
    window.addEventListener('pointercancel', cancelPointerDrag, true);
  }

  function movePointerDrag(event: PointerEvent) {
    if (!pointerDrag || event.pointerId !== pointerDrag.pointerId) return;
    const moved =
      pointerDrag.moved ||
      Math.hypot(
        event.clientX - pointerDrag.startX,
        event.clientY - pointerDrag.startY
      ) >= 4;
    pointerDrag = {
      ...pointerDrag,
      x: event.clientX,
      y: event.clientY,
      moved
    };
    if (!moved) return;
    event.preventDefault();
    suppressClickId = pointerDrag.id;
    updatePointerDrop(event.clientX, event.clientY);
  }

  function updatePointerDrop(clientX: number, clientY: number) {
    const container = document
      .elementFromPoint(clientX, clientY)
      ?.closest<HTMLElement>('[data-file-tree-drop-container]');
    if (!container) {
      dropContainer = null;
      dropSection = null;
      dropIndex = null;
      dropBeforeId = undefined;
      return;
    }
    const containerId = container.dataset.fileTreeDropContainer as
      | DropContainer
      | undefined;
    const section = container.dataset.section as
      | keyof FileTreeToolbarPreferences
      | undefined;
    const orientation = container.dataset.orientation;
    if (!containerId || !section || !orientation) return;

    const rows = Array.from(
      container.querySelectorAll<HTMLElement>('[data-file-tree-action-id]')
    ).filter(
      (row) =>
        row.dataset.fileTreeActionId !== pointerDrag?.id &&
        row.closest('[data-file-tree-drop-container]') === container
    );
    let index = rows.length;
    for (let i = 0; i < rows.length; i += 1) {
      const rect = rows[i].getBoundingClientRect();
      const before =
        orientation === 'horizontal'
          ? clientX < rect.left + rect.width / 2
          : clientY < rect.top + rect.height / 2;
      if (before) {
        index = i;
        break;
      }
    }
    dropContainer = containerId;
    dropSection = section;
    dropIndex = index;
    dropBeforeId = rows[index]?.dataset.fileTreeActionId;
    if (containerId === 'top' && !dropBeforeId) {
      const displayedIds = new Set(
        displayedToolbarActions.map((action) => action.id)
      );
      dropBeforeId = configuredToolbarActions.find(
        (action) => !displayedIds.has(action.id)
      )?.id;
    }
  }

  function finishPointerDrag(event: PointerEvent) {
    if (!pointerDrag || event.pointerId !== pointerDrag.pointerId) return;
    const drag = pointerDrag;
    if (drag.moved) event.preventDefault();
    if (
      drag.moved &&
      dropSection &&
      dropIndex !== null &&
      !(
        dropSection === 'more' &&
        preferences.toolbar.includes(drag.id) &&
        preferences.toolbar.length === 1
      )
    ) {
      persist(
        moveFileTreeToolbarAction(
          preferences,
          drag.id,
          dropSection,
          dropBeforeId
        )
      );
    }
    cleanupPointerDrag();
    setTimeout(() => {
      if (suppressClickId === drag.id) suppressClickId = null;
    }, 0);
  }

  function cancelPointerDrag(event: PointerEvent) {
    if (!pointerDrag || event.pointerId !== pointerDrag.pointerId) return;
    cleanupPointerDrag();
  }

  function cleanupPointerDrag() {
    window.removeEventListener('pointermove', movePointerDrag, true);
    window.removeEventListener('pointerup', finishPointerDrag, true);
    window.removeEventListener('pointercancel', cancelPointerDrag, true);
    pointerDrag = null;
    dropContainer = null;
    dropSection = null;
    dropIndex = null;
    dropBeforeId = undefined;
  }

  function placeholderAt(container: DropContainer, index: number): boolean {
    return dropContainer === container && dropIndex === index;
  }

  function closeMenu() {
    moreOpen = false;
    customizing = false;
    hoveredMenuActionId = null;
    pluginEffects = {};
    cleanupPointerDrag();
  }

  function handleMenuKeydown(event: KeyboardEvent) {
    if (
      customizing ||
      !['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)
    )
      return;
    const items = Array.from(
      (event.currentTarget as HTMLElement).querySelectorAll<HTMLButtonElement>(
        '[role="menuitem"]'
      )
    );
    if (!items.length) return;
    event.preventDefault();
    const current = items.indexOf(document.activeElement as HTMLButtonElement);
    const next =
      event.key === 'Home'
        ? 0
        : event.key === 'End'
          ? items.length - 1
          : (current + (event.key === 'ArrowDown' ? 1 : -1) + items.length) %
            items.length;
    items[next].focus();
  }
</script>

{#snippet actionIcon(action: CreateAction, className = 'size-3.5')}
  {#if action.type === 'plugin'}
    <PluginIcon
      pluginId={action.pluginId}
      file={action.button.icon ?? ''}
      class={className}
    />
  {:else if action.type === 'template'}
    <NoteKindIcon
      kind={pluginTemplateNoteKind(action.pluginId, action.templateId)}
      class={className}
    />
  {:else if action.id === 'note'}
    <FilePlus2 class={className} />
  {:else if action.id === 'folder'}
    <FolderPlus class={className} />
  {:else if action.id === 'drawing'}
    <PencilRuler class={className} />
  {:else if action.id === 'ink'}
    <Feather class={className} />
  {:else if action.id === 'kanban'}
    <SquareKanban class={className} />
  {:else}
    <FileUp class={className} />
  {/if}
{/snippet}

<!--
  The `min-width` is a floor of "overflow trigger + one action". This row is
  the only shrinkable thing in the file-tree header (the sort control beside it
  is `shrink-0`), so without a floor a wide sort control squeezes it to nothing
  and `justify-end` + `overflow-hidden` clip the leading create buttons out of
  view — unreachable, and not in the ⋯ menu either, because as far as the
  capacity maths was concerned they were "shown". Overflowing the header
  instead is what tells FileExplorer to collapse the sort control and hand the
  space back.
-->
<div
  bind:this={root}
  data-file-tree-drop-container="top"
  data-section="toolbar"
  data-orientation="horizontal"
  class="relative flex min-w-0 flex-1 items-center justify-end gap-1"
  style="min-width: {FILE_TREE_TOOLBAR_MIN_PX}px;"
>
  <span
    bind:this={mainLabelMeasure}
    aria-hidden="true"
    class="pointer-events-none invisible absolute whitespace-nowrap text-xs font-medium"
    >{mainAction ? labelFor(mainAction) : ''}</span
  >
  <!-- The padding, cancelled by the margin, keeps the main button's 2px focus
       ring inside the clip. -->
  <div
    class="-m-0.5 flex min-w-0 flex-1 items-center gap-1 overflow-hidden p-0.5"
  >
    {#each renderedTopActions as action, index (action.id)}
      {@const main = index === 0 && !placeholderAt('top', 0)}
      <!-- A drop in front of the row previews the new main button. -->
      {#if placeholderAt('top', index)}
        <div
          class={index === 0
            ? 'h-8 min-w-0 flex-1 rounded-md border border-dashed border-primary bg-primary/10'
            : 'h-7 w-7 shrink-0 rounded-md border border-dashed border-primary bg-primary/10'}
          aria-hidden="true"
        ></div>
      {/if}
      <div
        role="group"
        aria-label={labelFor(action)}
        data-file-tree-action-id={action.id}
        class={main
          ? 'relative min-w-0 flex-1 touch-none'
          : 'relative shrink-0 touch-none'}
        onpointerdown={(event) =>
          startPointerDrag(event, action.id, 'horizontal')}
      >
        <Button
          variant="ghost"
          size={main ? 'sm' : 'icon'}
          onclick={(event) => runAction(action, event.currentTarget)}
          title={labelFor(action)}
          aria-label={labelFor(action)}
          class={main
            ? FILE_TREE_MAIN_ACTION_CLASS
            : 'size-7 cursor-grab text-muted-foreground focus-visible:ring-0 focus-visible:ring-offset-0 active:cursor-grabbing'}
        >
          {@render actionIcon(action)}
          {#if main}<span class="min-w-0 truncate">{labelFor(action)}</span
            >{/if}
        </Button>
      </div>
    {/each}
    {#if placeholderAt('top', renderedTopActions.length)}
      <div
        class="h-7 w-7 shrink-0 rounded-md border border-dashed border-primary bg-primary/10"
        aria-hidden="true"
      ></div>
    {/if}
  </div>

  <Popover.Root
    bind:open={moreOpen}
    onOpenChange={(open) => {
      if (open) pluginEffects = {};
      else closeMenu();
    }}
  >
    <Popover.Trigger>
      {#snippet child({ props })}
        <Button
          {...props}
          variant="ghost"
          size="icon"
          title={tUi('fileTree.toolbar.more')}
          aria-label={tUi('fileTree.toolbar.more')}
          class="h-8 w-7 shrink-0 text-muted-foreground focus-visible:ring-0 focus-visible:ring-offset-0"
        >
          <ChevronDown class="size-3.5" />
        </Button>
      {/snippet}
    </Popover.Trigger>
    <Popover.Portal>
      <Popover.Content
        side="bottom"
        align="end"
        sideOffset={4}
        role={customizing ? 'dialog' : 'menu'}
        aria-label={tUi('fileTree.toolbar.more')}
        onkeydown={handleMenuKeydown}
        onCloseAutoFocus={(event) => {
          if (settingsDialog.open) event.preventDefault();
        }}
        class="z-[400] w-64 rounded-lg border border-border bg-popover text-popover-foreground shadow-overlay focus:outline-none"
      >
        {#if customizing}
          <div class="border-b border-border px-3 py-2">
            <div class="flex items-center justify-between gap-2">
              <span class="text-sm font-medium">
                {tUi('fileTree.toolbar.customize')}
              </span>
              <Button
                variant="ghost"
                size="icon"
                class="size-7"
                title={tUi('fileTree.toolbar.restore')}
                aria-label={tUi('fileTree.toolbar.restore')}
                onclick={resetPreferences}
              >
                <RotateCcw class="size-3.5" />
              </Button>
            </div>
            <p class="mt-0.5 text-xs text-muted-foreground">
              {tUi('fileTree.toolbar.customizeHint')}
            </p>
          </div>

          <div class="max-h-[min(28rem,70vh)] select-none overflow-y-auto p-2">
            <p
              class="px-1 pb-1 text-[10px] font-medium uppercase tracking-wider text-muted-foreground"
            >
              {tUi('fileTree.toolbar.shown')}
            </p>
            <div
              role="list"
              aria-label={tUi('fileTree.toolbar.shown')}
              data-file-tree-drop-container="custom-toolbar"
              data-section="toolbar"
              data-orientation="vertical"
              class="min-h-9 space-y-0.5 rounded-md"
            >
              {#each renderedCustomToolbarActions as action, index (action.id)}
                {#if placeholderAt('custom-toolbar', index)}
                  <div
                    class="h-8 rounded-md border border-dashed border-primary bg-primary/10"
                    aria-hidden="true"
                  ></div>
                {/if}
                <div
                  role="listitem"
                  data-file-tree-action-id={action.id}
                  class="group flex touch-none select-none cursor-grab items-center gap-2 rounded-md px-1.5 py-1.5 hover:bg-accent active:cursor-grabbing"
                  onpointerdown={(event) =>
                    startPointerDrag(event, action.id, 'vertical')}
                >
                  <GripVertical
                    class="size-3.5 shrink-0 cursor-grab text-muted-foreground"
                  />
                  {@render actionIcon(action, 'size-4 shrink-0')}
                  <span class="min-w-0 flex-1 truncate text-sm"
                    >{labelFor(action)}</span
                  >
                </div>
              {/each}
              {#if placeholderAt('custom-toolbar', renderedCustomToolbarActions.length)}
                <div
                  class="h-8 rounded-md border border-dashed border-primary bg-primary/10"
                  aria-hidden="true"
                ></div>
              {/if}
            </div>

            <p
              class="mt-3 px-1 pb-1 text-[10px] font-medium uppercase tracking-wider text-muted-foreground"
            >
              {tUi('fileTree.toolbar.more')}
            </p>
            <div
              role="list"
              aria-label={tUi('fileTree.toolbar.more')}
              data-file-tree-drop-container="custom-more"
              data-section="more"
              data-orientation="vertical"
              class="min-h-9 space-y-0.5 rounded-md"
            >
              {#each renderedCustomMoreActions as action, index (action.id)}
                {#if placeholderAt('custom-more', index)}
                  <div
                    class="h-8 rounded-md border border-dashed border-primary bg-primary/10"
                    aria-hidden="true"
                  ></div>
                {/if}
                <div
                  role="listitem"
                  data-file-tree-action-id={action.id}
                  class="group flex touch-none select-none cursor-grab items-center gap-2 rounded-md px-1.5 py-1.5 hover:bg-accent active:cursor-grabbing"
                  onpointerdown={(event) =>
                    startPointerDrag(event, action.id, 'vertical')}
                >
                  <GripVertical
                    class="size-3.5 shrink-0 cursor-grab text-muted-foreground"
                  />
                  {@render actionIcon(action, 'size-4 shrink-0')}
                  <span class="min-w-0 flex-1 truncate text-sm"
                    >{labelFor(action)}</span
                  >
                </div>
              {/each}
              {#if placeholderAt('custom-more', renderedCustomMoreActions.length)}
                <div
                  class="h-8 rounded-md border border-dashed border-primary bg-primary/10"
                  aria-hidden="true"
                ></div>
              {/if}
            </div>
          </div>

          <div class="flex justify-end border-t border-border px-3 py-2">
            <Button
              size="sm"
              class="h-7 px-3 text-xs"
              onclick={() => closeMenu()}
            >
              {tUi('fileTree.toolbar.done')}
            </Button>
          </div>
        {:else}
          <div class="select-none p-1">
            {#each menuActions as action (action.id)}
              <button
                type="button"
                role="menuitem"
                aria-haspopup={action.type === 'plugin' &&
                action.button.opensMenu
                  ? 'menu'
                  : undefined}
                aria-expanded={action.type === 'plugin' &&
                action.button.opensMenu
                  ? hoveredMenuActionId === action.id
                  : undefined}
                class="flex w-full items-center gap-2.5 rounded-md px-3 py-2 text-left text-xs transition-colors hover:bg-accent hover:text-accent-foreground"
                class:bg-accent={hoveredMenuActionId === action.id &&
                  action.type === 'plugin' &&
                  action.button.opensMenu}
                class:text-accent-foreground={hoveredMenuActionId ===
                  action.id &&
                  action.type === 'plugin' &&
                  action.button.opensMenu}
                onpointerenter={(event) =>
                  handleMenuActionEnter(action, event.currentTarget)}
                onclick={(event) =>
                  runAction(action, event.currentTarget, 'submenu')}
              >
                {@render actionIcon(action, 'size-4 shrink-0')}
                <span class="flex-1 truncate">{labelFor(action)}</span>
                {#if action.type === 'plugin' && action.button.opensMenu}
                  <ChevronRight class="size-4 shrink-0 text-current" />
                {/if}
              </button>
            {/each}
            {#if menuActions.length > 0}
              <div class="my-1 border-t border-border"></div>
            {/if}
            <button
              type="button"
              role="menuitem"
              class="flex w-full items-center gap-2.5 rounded-md px-3 py-2 text-left text-xs transition-colors hover:bg-accent hover:text-accent-foreground"
              onpointerenter={() => {
                hoveredMenuActionId = null;
                closePluginMenu();
              }}
              onclick={() => {
                closePluginMenu();
                customizing = true;
              }}
            >
              <Settings2 class="size-4 shrink-0" />
              <span>{tUi('fileTree.toolbar.customize')}</span>
            </button>
          </div>
        {/if}
      </Popover.Content>
    </Popover.Portal>
  </Popover.Root>
</div>

{#if pointerDrag?.moved && draggedAction}
  <Portal to="body">
    <div
      class="pointer-events-none fixed z-[500] rounded-md border border-border bg-popover text-popover-foreground opacity-95 shadow-lg"
      style:left={`${pointerDrag.x - pointerDrag.grabX}px`}
      style:top={`${pointerDrag.y - pointerDrag.grabY}px`}
      style:width={`${pointerDrag.width}px`}
      style:height={`${pointerDrag.height}px`}
      aria-hidden="true"
    >
      {#if pointerDrag.orientation === 'horizontal'}
        <div class="flex h-full w-full items-center justify-center rounded-md">
          {@render actionIcon(draggedAction)}
        </div>
      {:else}
        <div class="flex h-full items-center gap-2 px-1.5">
          <GripVertical class="size-3.5 shrink-0 text-muted-foreground" />
          {@render actionIcon(draggedAction, 'size-4 shrink-0')}
          <span class="min-w-0 flex-1 truncate text-sm">
            {labelFor(draggedAction)}
          </span>
        </div>
      {/if}
    </div>
  </Portal>
{/if}
