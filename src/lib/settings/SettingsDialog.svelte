<script lang="ts">
  import { accountNeedsAttention } from '$lib/notifications/problems';
  import ProblemMark from '$lib/notifications/ProblemMark.svelte';
  import { tick } from 'svelte';
  import { Dialog } from 'bits-ui';
  import { isTauri } from '$lib/api/core';
  import { hostingServer } from '$lib/browser/server';
  import { authSession } from '$lib/api/auth.svelte';
  import { X, Search, ChevronRight } from '@lucide/svelte';
  import { Settings as SettingsIcon } from '@jis3r/icons';
  import CuedIcon from '$lib/components/icons/CuedIcon.svelte';
  import SettingControl from './SettingControl.svelte';
  import PluginsOverview from '$lib/plugins/PluginsOverview.svelte';
  import PluginIcon from '$lib/plugins/PluginIcon.svelte';
  import PluginActions from '$lib/plugins/PluginActions.svelte';
  import PluginNativeToolsSection from '$lib/plugins/PluginNativeToolsSection.svelte';
  import PluginTextCheckersSection from '$lib/plugins/PluginTextCheckersSection.svelte';
  import PluginBackgroundWorkSection from '$lib/plugins/PluginBackgroundWorkSection.svelte';
  import {
    SCHEMA,
    closeSettings,
    getSettingValue,
    isCategoryVisible,
    isSectionVisible,
    isVisible,
    settingsDialog
  } from './store.svelte';
  import { FALLBACK_ICON, SETTINGS_ICONS } from './icons';
  import { tDescription, tLabel, tUi } from './i18n.svelte';
  import type { Category, Section, Setting } from './types';
  import {
    groupedCommands,
    displayCommandGroups,
    displayCommandGroupLabel,
    commandLabel,
    hotkeyTextMatches,
    type DisplayCommandGroup,
    type CommandDefinition
  } from '$lib/hotkeys/catalogue';
  import { displayBinding } from '$lib/hotkeys/format';
  import { getBinding } from '$lib/hotkeys/store.svelte';
  import {
    PLUGINS_CATEGORY_ID,
    pluginSettingsCategory,
    pluginSettingsSectionsFor
  } from '$lib/plugins/settings-bridge';
  import {
    pluginOverview,
    pluginsWithSettings
  } from '$lib/plugins/manage.svelte';
  import { allPlugins, pluginById } from '$lib/plugins/registry.svelte';
  import { resolvePluginStringOptional } from '$lib/plugins/plugin-i18n';
  import AccountUnavailable from '$lib/browser/AccountUnavailable.svelte';

  /** Whether this window can reach a sync server: the app always can, a
   *  browser where a server hosts the page. A session kept while the server
   *  is out of reach still gets its account controls. */
  let hosted = $state(isTauri());
  if (!isTauri())
    void hostingServer().then((server) => (hosted = server !== null));
  const accountReachable = $derived(hosted || authSession.current !== null);

  // The synthetic "Plugins" category appears whenever any plugin is installed
  // (even one with no settings — it still needs a home in the management
  // overview). Its sections are the enabled plugins' settings, if any.
  const pluginCategory = $derived.by<Category | null>(() => {
    if (allPlugins().length === 0) return null;
    return {
      id: PLUGINS_CATEGORY_ID,
      icon: 'puzzle',
      sections: pluginSettingsCategory()?.sections ?? []
    };
  });

  const allCategories = $derived.by<Category[]>(() =>
    pluginCategory ? [...SCHEMA.categories, pluginCategory] : SCHEMA.categories
  );

  let activeCategoryId = $state<string>(SCHEMA.categories[0]?.id ?? '');
  // Which plugin's settings are shown while the Plugins category is active.
  // `null` shows the management overview instead.
  let activePluginId = $state<string | null>(null);
  let pluginsExpanded = $state(false);
  let query = $state('');

  function selectCategory(id: string): void {
    activeCategoryId = id;
    activePluginId = null;
  }

  function selectPluginOverview(): void {
    activeCategoryId = PLUGINS_CATEGORY_ID;
    activePluginId = null;
  }

  function selectPlugin(id: string): void {
    activeCategoryId = PLUGINS_CATEGORY_ID;
    activePluginId = id;
    pluginsExpanded = true;
  }

  const paneHeadingId = $props.id();
  let pane = $state<HTMLElement | null>(null);
  let paneEnd = $state<HTMLElement | null>(null);
  let moreBelow = $state(false);
  let deepLinked = false;

  $effect(() => {
    if (!pane || !paneEnd) return;
    const observer = new IntersectionObserver(
      ([entry]) => (moreBelow = !entry.isIntersecting),
      { root: pane }
    );
    observer.observe(paneEnd);
    return () => observer.disconnect();
  });

  /** A link that swaps the pane removes the focused element, and the focus
   *  trap would then fall back to the search box. Land on the new pane. */
  function focusPane(): void {
    void tick().then(() => pane?.focus({ preventScroll: true }));
  }

  // Honor a deep-link requested via openSettings('<category>') — e.g. a
  // notification jumping to the Plugins overview. Consumed once.
  $effect(() => {
    const requested = settingsDialog.requestedCategory;
    if (requested) {
      // A search would hide the requested category behind the first match.
      query = '';
      const plugin = settingsDialog.requestedPlugin;
      if (requested === PLUGINS_CATEGORY_ID && plugin) selectPlugin(plugin);
      else selectCategory(requested);
      settingsDialog.requestedCategory = null;
      settingsDialog.requestedPlugin = null;
      deepLinked = true;
      focusPane();
    }
  });

  const lowerQuery = $derived(query.trim().toLowerCase());
  const catalogueHotkeyGroups = groupedCommands();
  const globalShortcutsEnabled = $derived(
    getSettingValue('hotkeys.globalShortcuts') === true
  );

  const hotkeyGroups = $derived.by<DisplayCommandGroup[]>(() => {
    return displayCommandGroups(catalogueHotkeyGroups, globalShortcutsEnabled);
  });

  function hotkeyGroupLabel(group: DisplayCommandGroup): string {
    return displayCommandGroupLabel(group);
  }

  function hotkeyCommandMatches(
    cmd: CommandDefinition,
    groupLabel: string
  ): boolean {
    const current = getBinding(cmd.id);
    const display = displayBinding(current) || tUi('hotkeys.unset');
    return hotkeyTextMatches(lowerQuery, [
      cmd.id,
      commandLabel(cmd),
      groupLabel,
      current ?? '',
      display,
      tLabel('settings', 'hotkeys.panel')
    ]);
  }

  function hotkeysPanelMatches(): boolean {
    if (!lowerQuery) return true;
    return hotkeyGroups.some((group) => {
      const label = hotkeyGroupLabel(group);
      return group.commands.some((cmd) => hotkeyCommandMatches(cmd, label));
    });
  }

  function settingMatches(s: Setting): boolean {
    if (!lowerQuery) return true;
    if (s.id === 'hotkeys.panel' && hotkeysPanelMatches()) return true;
    const haystack = [
      s.id,
      tLabel('settings', s.id),
      tDescription('settings', s.id) ?? ''
    ]
      .join(' ')
      .toLowerCase();
    return haystack.includes(lowerQuery);
  }

  function visibleSettingsIn(cat: Category): Setting[] {
    const all: Setting[] = [];
    for (const sec of cat.sections) {
      if (!isSectionVisible(sec)) continue;
      for (const s of sec.settings) {
        if (isVisible(s) && settingMatches(s)) all.push(s);
      }
    }
    return all;
  }

  const visibleCategories = $derived.by(() => {
    const onPlatform = allCategories.filter(isCategoryVisible);
    if (!lowerQuery) return onPlatform;
    return onPlatform.filter((c) => visibleSettingsIn(c).length > 0);
  });

  const activeCategory = $derived(
    visibleCategories.find((c) => c.id === activeCategoryId) ??
      visibleCategories[0]
  );

  const isPluginsCategory = $derived(
    activeCategory?.id === PLUGINS_CATEGORY_ID
  );
  const showingPluginOverview = $derived(
    isPluginsCategory && activePluginId === null
  );

  /** Sections to render in the right pane for the current selection. */
  const sectionsToRender = $derived.by<Section[]>(() => {
    if (!activeCategory) return [];
    if (isPluginsCategory && activePluginId) {
      return pluginSettingsSectionsFor(activePluginId);
    }
    return activeCategory.sections;
  });

  /** Heading for the right pane: plugin name when a plugin is selected. */
  const paneHeading = $derived.by(() => {
    if (!activeCategory) return '';
    if (isPluginsCategory && activePluginId) {
      return pluginById(activePluginId)?.manifest.name ?? activePluginId;
    }
    return tLabel('categories', activeCategory.id);
  });

  /** A selected plugin's own description, shown as its in-app documentation. */
  const paneDescription = $derived.by<string | undefined>(() => {
    if (!(isPluginsCategory && activePluginId)) return undefined;
    return resolvePluginStringOptional(
      activePluginId,
      pluginById(activePluginId)?.manifest.descriptionKey
    );
  });

  const activePluginEntry = $derived(
    isPluginsCategory && activePluginId
      ? pluginOverview().find((entry) => entry.id === activePluginId)
      : undefined
  );

  function openHotkeys(): void {
    query = '';
    selectCategory('hotkeys');
    focusPane();
  }

  function categoryIcon(name: string | undefined) {
    if (!name) return FALLBACK_ICON;
    return SETTINGS_ICONS[name] ?? FALLBACK_ICON;
  }
</script>

<Dialog.Root
  bind:open={settingsDialog.open}
  onOpenChange={(o: boolean) => {
    if (!o) closeSettings();
  }}
>
  <Dialog.Portal>
    <Dialog.Overlay
      class="fixed inset-0 z-350 bg-scrim backdrop-blur-sm data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0"
    />
    <Dialog.Content
      onOpenAutoFocus={(event: Event) => {
        if (!deepLinked && !settingsDialog.requestedCategory) return;
        deepLinked = false;
        event.preventDefault();
        focusPane();
      }}
      class="fixed left-1/2 top-1/2 z-350 grid h-[80vh] w-[min(960px,92vw)] -translate-x-1/2 -translate-y-1/2 grid-rows-[auto_1fr] overflow-hidden rounded-lg border border-border bg-background text-foreground shadow-xl focus:outline-none"
    >
      <header
        class="flex items-center gap-3 border-b border-border bg-card px-4 py-3"
      >
        <!--
          The gear is the app's settings mark, moved off the top-bar
          button (static there) and onto the dialog title, where it has
          something to say: it takes a half-turn every time the user
          picks another category, so the rail selection registers.
        -->
        <CuedIcon
          icon={SettingsIcon}
          cue={activeCategoryId}
          mode="toggle"
          size={18}
          class="text-muted-foreground"
        />
        <Dialog.Title class="text-base font-semibold"
          >{tUi('title')}</Dialog.Title
        >

        <div class="relative ml-4 flex-1">
          <Search
            class="pointer-events-none absolute left-2 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground"
          />
          <input
            type="search"
            bind:value={query}
            placeholder={tUi('search')}
            class="h-8 w-full rounded-md border border-input bg-background pl-7 pr-2 text-sm placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          />
        </div>

        <Dialog.Close
          class="rounded-md p-1.5 text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          aria-label={tUi('close')}
        >
          <X class="size-4" />
        </Dialog.Close>
      </header>

      <div class="grid min-h-0 grid-cols-[200px_1fr] divide-x divide-border">
        <!-- Left rail: categories -->
        <nav class="overflow-y-auto bg-card/40 py-2">
          {#if visibleCategories.length === 0}
            <p class="px-4 py-3 text-xs text-muted-foreground">
              {tUi('empty')}
            </p>
          {/if}
          {#each visibleCategories as cat (cat.id)}
            {@const Icon = categoryIcon(cat.icon)}
            {#if cat.id === PLUGINS_CATEGORY_ID}
              <!-- Plugins is the one expandable category: the row selects the
                   management overview, the chevron reveals per-plugin settings. -->
              {@const children = pluginsWithSettings()}
              <div class="flex items-stretch">
                <button
                  type="button"
                  onclick={selectPluginOverview}
                  class="flex min-w-0 flex-1 items-center gap-2 px-3 py-2 text-left text-sm transition-colors duration-75 {showingPluginOverview
                    ? 'bg-accent text-accent-foreground'
                    : 'text-foreground hover:bg-accent/60'}"
                >
                  <Icon
                    class="size-3.5 shrink-0 {showingPluginOverview
                      ? 'text-accent-brand'
                      : 'text-muted-foreground'}"
                  />
                  <span class="truncate">{tLabel('categories', cat.id)}</span>
                </button>
                {#if children.length > 0}
                  <button
                    type="button"
                    aria-label={tLabel('categories', cat.id)}
                    aria-expanded={pluginsExpanded}
                    onclick={() => (pluginsExpanded = !pluginsExpanded)}
                    class="flex shrink-0 items-center justify-center px-2.5 text-muted-foreground transition-colors duration-75 hover:bg-accent/60 hover:text-foreground"
                  >
                    <ChevronRight
                      class="size-3.5 transition-transform {pluginsExpanded
                        ? 'rotate-90'
                        : ''}"
                    />
                  </button>
                {/if}
              </div>
              {#if pluginsExpanded}
                {#each children as child (child.id)}
                  {@const childActive =
                    isPluginsCategory && activePluginId === child.id}
                  {@const childIcon = pluginById(child.id)?.manifest.icon}
                  <button
                    type="button"
                    onclick={() => selectPlugin(child.id)}
                    class="flex w-full items-center gap-2 py-1.5 pl-6 pr-3 text-left text-sm transition-colors duration-75 {childActive
                      ? 'bg-accent text-accent-foreground'
                      : 'text-foreground hover:bg-accent/60'}"
                  >
                    {#if childIcon}
                      <PluginIcon
                        pluginId={child.id}
                        file={childIcon}
                        class="size-3.5 shrink-0 text-muted-foreground"
                      />
                    {:else}
                      {@const Puzzle = categoryIcon('puzzle')}
                      <Puzzle class="size-3.5 shrink-0 text-muted-foreground" />
                    {/if}
                    <span class="truncate">{child.name}</span>
                  </button>
                {/each}
              {/if}
            {:else}
              {@const isActive = activeCategory?.id === cat.id}
              <button
                type="button"
                onclick={() => selectCategory(cat.id)}
                class="flex w-full items-center gap-2 px-3 py-2 text-left text-sm transition-colors duration-75 {isActive
                  ? 'bg-accent text-accent-foreground'
                  : 'text-foreground hover:bg-accent/60'}"
              >
                <!-- The chosen category's icon carries the brand accent; the
                     row wash stays neutral. -->
                <Icon
                  class="size-3.5 shrink-0 {isActive
                    ? 'text-accent-brand'
                    : 'text-muted-foreground'}"
                />
                <span class="truncate">{tLabel('categories', cat.id)}</span>
                {#if cat.id === 'account' && accountNeedsAttention()}
                  <ProblemMark />
                {/if}
              </button>
            {/if}
          {/each}
        </nav>

        <!-- Right pane: sections + settings -->
        <!-- The bottom fades out while there is more to scroll to, so a row at
             the edge does not look cut off. -->
        <section
          bind:this={pane}
          tabindex="-1"
          aria-labelledby={paneHeadingId}
          class="themed-scrollbar overflow-y-auto px-6 pb-6 pt-5 focus:outline-none {moreBelow
            ? '[mask-image:linear-gradient(to_bottom,black_calc(100%-3.5rem),transparent)]'
            : ''}"
        >
          {#if activeCategory}
            <div class="flex items-center justify-between gap-4">
              <h2 id={paneHeadingId} class="text-base font-semibold">
                {paneHeading}
              </h2>
              {#if activePluginEntry}
                <div class="-mr-2 flex shrink-0 items-center gap-0.5">
                  <PluginActions
                    entry={activePluginEntry}
                    onOpenHotkeys={openHotkeys}
                  />
                </div>
              {/if}
            </div>
            {#if paneDescription}
              <p class="mt-1 text-sm text-muted-foreground">
                {paneDescription}
              </p>
            {/if}
            {#if activeCategory.id === 'account' && !accountReachable}
              <AccountUnavailable class="mt-5" />
            {:else if showingPluginOverview}
              <PluginsOverview
                onOpenSettings={(id) => {
                  selectPlugin(id);
                  focusPane();
                }}
                onOpenHotkeys={openHotkeys}
              />
            {:else}
              {#each sectionsToRender as sec (sec.id)}
                {@const visibleSettings = isSectionVisible(sec)
                  ? sec.settings.filter(
                      (s) => isVisible(s) && settingMatches(s)
                    )
                  : []}
                {#if visibleSettings.length > 0}
                  {#if sec.advanced && !lowerQuery}
                    <details class="group mt-5">
                      <summary
                        class="flex cursor-pointer list-none items-center gap-1 border-b border-border pb-1 text-xs font-semibold uppercase tracking-wide text-muted-foreground hover:text-foreground"
                      >
                        <span
                          class="transition-transform group-open:rotate-90"
                          aria-hidden="true">›</span
                        >
                        {tLabel('sections', sec.id)}
                      </summary>
                      <div class="divide-y divide-border">
                        {#each visibleSettings as s (s.id)}
                          <SettingControl setting={s} searchQuery={query} />
                        {/each}
                      </div>
                    </details>
                  {:else}
                    <div class="mt-5">
                      <h3
                        class="border-b border-border pb-1 text-xs font-semibold uppercase tracking-wide text-muted-foreground"
                      >
                        {tLabel('sections', sec.id)}
                      </h3>
                      <div class="divide-y divide-border">
                        {#each visibleSettings as s (s.id)}
                          <SettingControl setting={s} searchQuery={query} />
                        {/each}
                      </div>
                    </div>
                  {/if}
                {/if}
              {/each}
              {#if isPluginsCategory && activePluginId}
                <PluginNativeToolsSection pluginId={activePluginId} />
                <PluginTextCheckersSection pluginId={activePluginId} />
                <PluginBackgroundWorkSection pluginId={activePluginId} />
              {/if}
            {/if}
          {/if}
          <div bind:this={paneEnd} class="h-px"></div>
        </section>
      </div>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>
