<script lang="ts">
  import {
    mount,
    unmount,
    onDestroy,
    onMount,
    tick,
    type ComponentType,
    type Component
  } from 'svelte';
  import type {
    DockviewApi,
    IDockviewPanel,
    IContentRenderer,
    GroupPanelPartInitParameters,
    TabPartInitParameters,
    DockviewGroupPanel,
    DockviewTheme
  } from 'dockview';
  import { FilePlus, FileText, Search } from '@lucide/svelte';
  import { tooltip } from '$lib/actions/tooltip';
  import { Button } from '$lib/components/ui/button';
  import { openSearch } from '$lib/search/store.svelte';
  import { requestOpenNote } from '$lib/stores/open-note-intent.svelte';
  import NoteKindIcon from '$lib/components/NoteKindIcon.svelte';
  import TopBar from './DesktopTopBar.svelte';
  import FileExplorer from '$lib/components/FileExplorer.svelte';
  import LazyNoteSidebar from '$lib/components/LazyNoteSidebar.svelte';
  import { markStartupShellReady, startupShellReady } from '$lib/startup-ready';
  import NoteKindRenderer from '$lib/components/NoteKindRenderer.svelte';
  import { mountWhenFirstVisible } from './mount-when-visible';
  import { createPanelLifecyclePool } from './panel-lifecycle';
  import { keepNoteScroll } from './note-scroll';
  import { tabMemoryContext, type TabMemory } from '$lib/layout/tab-memory';
  import {
    dropStashedUndoForNote,
    stashRetainedUndoForNote
  } from '$lib/editor/retained-undo';
  import { dropParked } from '$lib/editor/folio/parked-cores';
  import ResizeHandle from '$lib/components/ResizeHandle.svelte';
  import LazySettingsDialog from '$lib/settings/LazySettingsDialog.svelte';
  import { PopoutHeaderAction } from './dockview-popout-action';
  import {
    ensureTabDragPin,
    startTabDragPin,
    stopTabDragPin
  } from './dockview-tab-drag-pin';
  import {
    focusExistingNoteWindow,
    focusMainWindow,
    isKnownNoteKind,
    isTauri,
    openNoteWindow,
    takeCreatedNotes
  } from '$lib/api';
  import { clearSavedLayout, loadSavedLayout, saveLayout } from '$lib/api';
  import { onAppClose } from '$lib/editor/suspend-flush';
  import { sanitizeDockBlob } from '$lib/desktop/dock-layout-restore';
  import { startPdfSearchIndexing } from '$lib/pdf/search-index-backfill';
  import { startNoteEvents } from '$lib/plugins/note-events';
  import { startPluginJobs } from '$lib/plugins/jobs';
  import { pruneHistoryOnStartup } from '$lib/history/retention';
  import {
    listen,
    TauriEventName,
    type NoteReplaced,
    type NoteWindowNotice
  } from '$lib/api/events';
  import {
    setActiveNote,
    unfollowNote,
    previewLeftSidebarWidth,
    previewRightSidebarWidth,
    setLeftSidebarWidth,
    setRightSidebarWidth,
    ui,
    toggleLeftSidebar,
    toggleRightSidebar,
    rightSidebarShown
  } from '$lib/state.svelte';
  import {
    ensureNoteLoaded,
    ensureTreeLoaded,
    loadTree,
    tree
  } from '$lib/stores/tree.svelte';
  import { prefersReducedMotion } from '$lib/reduce-motion.svelte';
  import { loadProfiles, profilesState } from '$lib/stores/profiles.svelte';
  import { i18n, tUi } from '$lib/settings/i18n.svelte';
  import { dockviewMessages } from './dockview-messages';
  import {
    desktopNoteSource,
    setDesktopNoteSource
  } from '$lib/stores/note-source.svelte';
  import { subscribeOpenNoteRequest } from '$lib/stores/open-note-intent.svelte';
  import { subscribeShowFolder } from '$lib/stores/show-folder-intent';
  import { takeOnboardingNote } from '$lib/onboarding/store.svelte';
  import { notesUnread } from '$lib/sync/pull-progress.svelte';
  import { runSync } from '$lib/sync/runner';
  import {
    pluginById,
    pluginNoteKind,
    pluginTabView
  } from '$lib/plugins/registry.svelte';
  import PluginTabView from '$lib/plugins/PluginTabView.svelte';
  import { onOpenTabView, tabViewPanelId } from '$lib/plugins/tab-views';
  import { viewText } from '$lib/plugins/view-schema';
  import { installFileDropRouter } from '$lib/file-drop';
  import { importPdfs } from '$lib/import-pdfs';
  import { pushToast } from '$lib/components/toast.svelte';
  import { currentNoteId } from '$lib/notes/replaced-ids';
  import { onNotesReplaced } from '$lib/sync/replaced-notes';
  import { settings } from '$lib/settings/store.svelte';
  import { getNoteStatus } from '$lib/stores/note-status.svelte';
  import { SvelteSet } from 'svelte/reactivity';
  import { dropDoesNothing } from './dock-drop-overlay';

  let dockHost: HTMLDivElement | null = $state(null);
  let dock: DockviewApi | null = null;
  let lastActiveGroup: DockviewGroupPanel | null = null;
  let fileExplorer = $state<FileExplorer>();
  const openPanels = new Map<string, IDockviewPanel>();
  let openPanelCount = $state(0);
  // Plugin tab views, by panel id.
  const viewPanels = new Map<string, IDockviewPanel>();
  let viewPanelCount = $state(0);
  // Notes whose tab is a preview: at most one per group, replaced by the
  // next preview open there. Not persisted, so a restored layout has none.
  const previewNotes = new SvelteSet<string>();
  // Preview notes the user pressed a key or pointer in. Only their saves pin
  // the tab, so a collaborator's edit or a load-time save leaves it a preview.
  const touchedPreviewNotes = new Set<string>();
  const previewTabsEnabled = $derived(
    (settings.values['general.previewTabs'] ?? true) as boolean
  );
  let layoutReady = $state(false);
  let saveLayoutTimer: ReturnType<typeof setTimeout> | null = null;
  let layoutPersistenceReady = false;
  const pendingTrayNotes: string[] = [];
  let pointerDraggedPanel: IDockviewPanel | null = null;
  let pointerTabDropTarget: {
    group: DockviewGroupPanel;
    index: number;
  } | null = null;
  /** The pointer dragging the tab. Another finger or pen neither moves the
   *  drop target nor ends the drag. */
  let dragPointerId: number | null = null;
  const reduceMotion = $derived(prefersReducedMotion());
  const dockviewTheme = $derived<DockviewTheme>({
    name: 'bridge',
    className: 'dockview-theme-bridge',
    tabAnimation: reduceMotion ? 'default' : 'smooth',
    dndTabIndicator: 'line'
  });
  type NotePanelComponent =
    | 'noteEditor'
    | 'freeformNote'
    | 'inkNote'
    | 'pdfNote'
    | 'kanbanNote'
    | 'pluginNote'
    | 'unknownNoteKind';

  function componentForNoteKind(
    kind: string | null | undefined
  ): NotePanelComponent {
    if (!isKnownNoteKind(kind)) {
      return pluginNoteKind(kind) ? 'pluginNote' : 'unknownNoteKind';
    }
    switch (kind) {
      case 'freeform':
        return 'freeformNote';
      case 'ink':
        return 'inkNote';
      case 'pdf':
        return 'pdfNote';
      case 'kanban':
        return 'kanbanNote';
      case 'markdown':
        return 'noteEditor';
    }
  }

  /**
   * Renders a Svelte component inside a dockview panel. Parameterised on
   * the component so the same renderer class serves both the markdown
   * NoteEditor and the freeform drawing canvas (and anything we add
   * later). The dockview `component` name (set in `openNote()` based on
   * `note.note_kind`) picks which renderer to instantiate via the
   * `createComponent` switch below.
   */
  const notePanelPool = createPanelLifecyclePool(2);

  class SvelteRenderer implements IContentRenderer {
    // Constructor-parameter property syntax (`constructor(private X)`)
    // isn't recognised by Svelte's <script> TypeScript pipeline, so the
    // fields are declared explicitly and assigned in the constructor.
    private el: HTMLElement = document.createElement('div');
    private instance: ReturnType<typeof mount> | null = null;
    private stopLifecycle: (() => void) | null = null;
    private stopShowing: (() => void) | null = null;
    private scroll: ReturnType<typeof keepNoteScroll> | null = null;
    private noteId: string | null = null;
    private memory: TabMemory = {};
    // Widening ComponentType to accept `any` props completely satisfies both the
    // Svelte 5 mount wrapper and the legacy class/functional definitions from
    // the WebStorm ambient module shim.
    private Component: ComponentType<any> | Component<any, any, any>;
    private noteKind: string | null;

    constructor(Component: any, noteKind: string | null = null) {
      this.Component = Component;
      this.noteKind = noteKind;
    }

    get element(): HTMLElement {
      return this.el;
    }

    init(parameters: GroupPanelPartInitParameters): void {
      this.el.style.height = '100%';
      this.el.style.width = '100%';
      const noteId = (parameters.params as { noteId?: string })?.noteId;
      if (!noteId) return;
      this.noteId = noteId;
      this.el.addEventListener('pointerdown', this.touch, true);
      this.el.addEventListener('keydown', this.touch, true);
      const scroll = (this.scroll = keepNoteScroll(this.el));
      const showing = parameters.api.onDidVisibilityChange(({ isVisible }) => {
        if (isVisible) {
          scroll.restore();
          this.memory.shown?.();
        } else scroll.stop();
      });
      this.stopShowing = () => showing.dispose();

      const noteKind =
        (parameters.params as { noteKind?: string } | undefined)?.noteKind ??
        this.noteKind;

      this.stopLifecycle = notePanelPool.register(parameters.api, {
        mount: () => {
          if (this.instance) return;
          // By using a type cast here, we satisfy mount's internal generics
          // while safely passing the verified noteId down to the target layout.
          this.instance = mount(this.Component as Component<any>, {
            target: this.el,
            props: { noteId, noteKind },
            context: tabMemoryContext(this.memory)
          });
          scroll.restore(true);
        },
        unmount: () => {
          stashRetainedUndoForNote(noteId);
          this.unmountInstance();
        },
        canHibernate: () => {
          const status = getNoteStatus(noteId);
          return (
            !status.collabOnline &&
            status.savingState !== 'pending' &&
            status.savingState !== 'saving' &&
            status.savingState !== 'error'
          );
        }
      });
    }

    private unmountInstance(): void {
      if (!this.instance) return;
      const current = this.instance;
      this.instance = null;
      for (const canvas of this.el.querySelectorAll('canvas')) {
        canvas.width = 0;
        canvas.height = 0;
      }
      void unmount(current).catch((err: unknown) =>
        console.error('[desktop] unmount failed', err)
      );
    }

    private touch = () => {
      if (this.noteId && previewNotes.has(this.noteId))
        touchedPreviewNotes.add(this.noteId);
    };

    dispose(): void {
      this.stopLifecycle?.();
      this.stopLifecycle = null;
      this.stopShowing?.();
      this.stopShowing = null;
      this.scroll?.dispose();
      this.scroll = null;
      this.el.removeEventListener('pointerdown', this.touch, true);
      this.el.removeEventListener('keydown', this.touch, true);
      if (this.noteId) dropStashedUndoForNote(this.noteId);
      this.unmountInstance();
      if (this.noteId) dropParked(this.noteId);
    }
  }

  type ViewParams = { pluginId?: string; viewId?: string };

  /** A plugin's tab view inside a dockview panel. */
  class TabViewRenderer implements IContentRenderer {
    private el: HTMLElement = document.createElement('div');
    private instance: ReturnType<typeof mount> | null = null;
    private stopWaiting: (() => void) | null = null;

    get element(): HTMLElement {
      return this.el;
    }

    init(parameters: GroupPanelPartInitParameters): void {
      this.el.style.height = '100%';
      this.el.style.width = '100%';
      const { pluginId, viewId } = parameters.params as ViewParams;
      if (!pluginId || !viewId) return;
      this.stopWaiting = mountWhenFirstVisible(parameters.api, () => {
        this.instance = mount(PluginTabView, {
          target: this.el,
          props: { pluginId, viewId }
        });
      });
    }

    dispose(): void {
      this.stopWaiting?.();
      if (this.instance) {
        void unmount(this.instance).catch((err: unknown) =>
          console.error('[desktop] unmount failed', err)
        );
        this.instance = null;
      }
    }
  }

  function tabViewTitle(pluginId: string, viewId: string): string | null {
    const ref = pluginTabView(pluginId, viewId);
    return ref
      ? viewText(pluginId, { key: ref.view.labelKey, params: {} })
      : null;
  }

  function isViewPanel(panel: IDockviewPanel): boolean {
    return !!(panel.params as ViewParams | undefined)?.viewId;
  }

  function followPanel(panel: IDockviewPanel | undefined) {
    setActiveNote(
      panel ? noteIdOf(panel) : null,
      !!panel && isViewPanel(panel)
    );
  }

  function openTabViewPanel(pluginId: string, viewId: string) {
    if (!dock) return;
    const id = tabViewPanelId(pluginId, viewId);
    const existing = dock.getPanel(id);
    if (existing) {
      existing.api.setActive();
      return;
    }
    if (dock.groups.length === 0) {
      dock.addGroup();
      lastActiveGroup = dock.groups[0];
    }
    const target = lastActiveGroup ?? dock.activeGroup ?? null;
    dock.addPanel({
      id,
      component: 'pluginTabView',
      title: tabViewTitle(pluginId, viewId) ?? viewId,
      params: { pluginId, viewId },
      ...(target ? { position: { referenceGroup: target } } : {})
    });
  }

  async function setupDockview() {
    if (!dockHost) return;
    const [{ DockviewComponent, DefaultTab }] = await Promise.all([
      import('dockview'),
      import('./dockview-theme.css')
    ]);

    const component = new DockviewComponent(dockHost, {
      createComponent: (options) => {
        switch (options.name) {
          case 'noteEditor':
            return new SvelteRenderer(NoteKindRenderer, 'markdown');
          case 'freeformNote':
            return new SvelteRenderer(NoteKindRenderer, 'freeform');
          case 'inkNote':
            return new SvelteRenderer(NoteKindRenderer, 'ink');
          case 'pdfNote':
            return new SvelteRenderer(NoteKindRenderer, 'pdf');
          case 'kanbanNote':
            return new SvelteRenderer(NoteKindRenderer, 'kanban');
          case 'pluginNote':
            return new SvelteRenderer(NoteKindRenderer, null);
          case 'unknownNoteKind':
            return new SvelteRenderer(NoteKindRenderer, null);
          case 'pluginTabView':
            return new TabViewRenderer();
          default:
            // Unknown renderer names must not fall back to markdown. A
            // binary/canvas note rendered in the text editor risks accidental
            // corruption on save.
            return new SvelteRenderer(NoteKindRenderer, null);
        }
      },
      defaultTabComponent: 'noteTab',
      createTabComponent: () => {
        const tab = new DefaultTab();
        const init = tab.init.bind(tab);
        tab.init = (parameters: TabPartInitParameters) => {
          init(parameters);
          tab.element.dataset.dockPanelId = parameters.api.id;
          if (parameters.tabLocation !== 'header') return;
          const fullTitle = tooltip(tab.element, parameters.title);
          tab.addDisposables(
            parameters.api.onDidTitleChange(({ title }) =>
              fullTitle.update(title)
            ),
            { dispose: fullTitle.destroy }
          );
        };
        return tab;
      },
      theme: dockviewTheme,
      messages: dockviewMessages(),
      disableFloatingGroups: false,
      disableDnd: false,
      // Pointer-driven tab drags avoid Chromium/Tauri's native HTML5 drag
      // cursor badge, which can render as a missing-glyph square beside the
      // mouse cursor. The seated tab visual is pinned by
      // dockview-tab-drag-pin.ts.
      dndStrategy: 'pointer',
      createRightHeaderActionComponent: () => new PopoutHeaderAction(dock)
    });

    dock = component.api;

    // v7 changed this payload from the panel itself to `{ panel, origin }`
    // so a handler can tell a user click from an API call; we treat both
    // the same, but the panel now has to be unwrapped.
    dock.onDidActivePanelChange((event) => {
      followPanel(event.panel);
      schedulePersist();
    });
    dock.onDidActiveGroupChange((group) => {
      if (group) lastActiveGroup = group;
    });
    dock.onDidRemovePanel((panel) => {
      const noteId = (panel.params as { noteId?: string } | undefined)?.noteId;
      if (noteId) {
        openPanels.delete(noteId);
        pinNote(noteId);
      }
      viewPanels.delete(panel.id);
      viewPanelCount = viewPanels.size;
      openPanelCount = openPanels.size;
      // The closed panel can still be the active one here.
      followPanel(dock?.activePanel);
      if (noteId) unfollowNote(noteId);
      schedulePersist();
    });
    dock.onDidAddPanel((panel) => {
      const noteId = (panel.params as { noteId?: string } | undefined)?.noteId;
      if (noteId) openPanels.set(noteId, panel);
      if (isViewPanel(panel)) viewPanels.set(panel.id, panel);
      viewPanelCount = viewPanels.size;
      openPanelCount = openPanels.size;
      schedulePersist();
    });
    dock.onDidLayoutChange(() => schedulePersist());

    /*
     * Tab/group drag → flag the <body> so freeform panels can opt out of
     * pointer events for the duration of the drag. That lets dockview's
     * own drop overlay receive the event cleanly even when an embedded
     * canvas editor has its own drag/drop handling.
     */
    ensureTabDragPin();
    dock.onWillDragPanel((event) => {
      pinNote(noteIdOf(event.panel));
      pointerDraggedPanel = event.panel;
      dragPointerId =
        'pointerId' in event.nativeEvent ? event.nativeEvent.pointerId : null;
      markDragging();
    });
    dock.onWillDragGroup((event) => {
      // The group it lands in may have a preview tab of its own.
      for (const panel of event.group.panels) pinNote(noteIdOf(panel));
      pointerDraggedPanel = null;
      pointerTabDropTarget = null;
      markDragging();
    });
    dock.onWillShowOverlay((event) => {
      if (dropDoesNothing(event, component.api.id)) event.preventDefault();
    });

    if (!profilesState.loaded) await loadProfiles();
    if (!tree.ready) await ensureTreeLoaded();

    const restored = tryRestoreLayout();
    layoutPersistenceReady = true;
    const onboardingNote = takeOnboardingNote();
    if (onboardingNote && tree.notesById[onboardingNote]) {
      void openNote(onboardingNote);
    } else if (!restored) {
      const first = pickInitialNote();
      if (first) void openNote(first);
    } else {
      schedulePersist();
    }

    lastActiveGroup = dock.activeGroup ?? lastActiveGroup;

    for (const id of pendingTrayNotes.splice(0)) void openNote(id);
    for (const req of pendingOpenNotes.splice(0))
      void openNote(req.id, req.opts);

    layoutReady = true;

    // Backfill PDF search text for any un-indexed PDFs (synced-in / pre-feature)
    // in the background so their content becomes searchable without opening them.
    startPdfSearchIndexing();
    startNoteEvents();
    startPluginJobs();
    // Sweep note history past the user's retention window.
    void pruneHistoryOnStartup();
  }

  function pickInitialNote(): string | null {
    return Object.keys(tree.notesById).find((id) => tree.isLive(id)) ?? null;
  }

  function tryRestoreLayout(): boolean {
    if (!dock) return false;
    const vaultId = profilesState.active;
    const saved = loadSavedLayout(vaultId);
    if (!saved || !saved.dock) return false;
    try {
      const sanitized = sanitizeDockBlob(
        saved.dock,
        (noteId) => {
          const note = tree.notesById[noteId];
          if (!note || !tree.isLive(noteId)) return null;
          return {
            component: componentForNoteKind(note.note_kind),
            title: note.title
          };
        },
        // Plugins may not have loaded yet; a view whose plugin turns out
        // to be off closes once it has.
        (pluginId, viewId) => ({
          component: 'pluginTabView',
          title: tabViewTitle(pluginId, viewId)
        })
      );
      if (!sanitized) {
        void clearSavedLayout(vaultId);
        return false;
      }
      const api = dock as unknown as { fromJSON: (s: unknown) => void };
      api.fromJSON(sanitized);
      openPanels.clear();
      viewPanels.clear();
      for (const panel of dock.panels) {
        const noteId = (panel.params as { noteId?: string } | undefined)
          ?.noteId;
        if (noteId) openPanels.set(noteId, panel);
        if (isViewPanel(panel)) viewPanels.set(panel.id, panel);
      }
      openPanelCount = openPanels.size;
      viewPanelCount = viewPanels.size;
      if (saved.activeNoteId) {
        const p = openPanels.get(saved.activeNoteId);
        p?.api.setActive();
      }
      layoutReady = true;
      return dock.panels.length > 0;
    } catch (err) {
      console.warn('[layout] restore failed, falling back', err);
      void clearSavedLayout(vaultId);
      return false;
    }
  }

  async function persistLayout() {
    if (saveLayoutTimer) clearTimeout(saveLayoutTimer);
    saveLayoutTimer = null;
    if (!dock || !layoutPersistenceReady) return;
    const json = (dock as unknown as { toJSON: () => unknown }).toJSON();
    await saveLayout(
      profilesState.active,
      json,
      dock.activePanel?.params?.noteId ?? null
    );
  }

  function schedulePersist() {
    if (!dock || !layoutPersistenceReady) return;
    if (saveLayoutTimer) clearTimeout(saveLayoutTimer);
    saveLayoutTimer = setTimeout(() => {
      void persistLayout().catch((err) =>
        console.warn('[layout] save failed', err)
      );
    }, 250);
  }

  type SplitDirection = 'right' | 'left' | 'above' | 'below' | 'within';
  interface OpenNoteOptions {
    splitDirection?: SplitDirection;
    referenceNoteId?: string;
    /** Add the tab without bringing it to the front. */
    background?: boolean;
    /** Open as the group's preview tab, replacing the one it has. */
    preview?: boolean;
  }

  function noteIdOf(panel: IDockviewPanel): string | null {
    return (panel.params as { noteId?: string } | undefined)?.noteId ?? null;
  }

  /** Turn a preview tab into a normal one. A no-op for any other note. */
  function pinNote(noteId: string | null) {
    if (!noteId) return;
    previewNotes.delete(noteId);
    touchedPreviewNotes.delete(noteId);
  }

  /**
   * A sync kept a note that was moved where this device cannot follow as a
   * copy with a new id (`sync/replaced-notes.ts`). Its tab carries on in the
   * copy, in the same place, once the editors have saved into it.
   */
  async function carryOnInCopies(replaced: NoteReplaced[]) {
    let carried = false;
    for (const { old_id, new_id } of replaced) {
      const panel = openPanels.get(old_id);
      if (!panel || !dock) continue;
      if (!tree.notesById[new_id]) await loadTree();
      const copy = tree.notesById[new_id];
      if (copy && !openPanels.has(new_id)) {
        const group = panel.group;
        dock.addPanel({
          id: `note:${new_id}`,
          component: componentForNoteKind(copy.note_kind),
          title: copy.title,
          params: { noteId: new_id, noteKind: copy.note_kind },
          position: {
            referenceGroup: group,
            index: group.panels.indexOf(panel)
          },
          ...(panel.api.isActive ? {} : { inactive: true })
        });
      }
      previewNotes.delete(old_id);
      panel.api.close();
      carried ||= !!copy;
    }
    if (carried)
      pushToast(tUi('notifications.sync.noteCopied'), { durationMs: 0 });
  }

  function activateOpenNote(panel: IDockviewPanel, opts: OpenNoteOptions) {
    if (!opts.preview) pinNote(noteIdOf(panel));
    panel.api.setActive();
  }

  // Counts foreground opens, so a preview that waited on a tree reload or
  // another window does not replace one picked after it.
  let opens = 0;
  // Open requests triggered from the file tree while Dockview is still
  // downloading during startup; replayed once layout restoration completes.
  const pendingOpenNotes: Array<{ id: string; opts: OpenNoteOptions }> = [];

  export async function openNote(id: string, opts: OpenNoteOptions = {}) {
    if (!dock || !layoutPersistenceReady) {
      if (!layoutReady) pendingOpenNotes.push({ id, opts });
      return;
    }
    const open = opts.background ? opens : ++opens;
    const overtaken = () =>
      !!opts.preview && previewTabsEnabled && open !== opens;
    // A sync or another window may have made it since the tree last loaded.
    const note =
      tree.notesById[id] ??
      ((await ensureNoteLoaded(id)) ? tree.notesById[id] : undefined);
    if (overtaken()) return;
    if (!note) {
      pushToast(tUi('editor.noteLink.unknown'));
      return;
    }

    // Stop if note is already open
    const existing = openPanels.get(id);
    if (existing) {
      activateOpenNote(existing, opts);
      return;
    }

    if (await focusExistingNoteWindow(id)) return;
    if (overtaken()) return;
    const openedWhileChecking = openPanels.get(id);
    if (openedWhileChecking) {
      activateOpenNote(openedWhileChecking, opts);
      return;
    }

    // Re-add a group if last panel was closed
    if (dock.groups.length === 0) {
      dock.addGroup();
      lastActiveGroup = dock.groups[0];
    }

    const preview = !!opts.preview && previewTabsEnabled;
    let replacedPreview: IDockviewPanel | undefined;
    let position:
      | { referencePanel: string; direction: SplitDirection }
      | { referenceGroup: DockviewGroupPanel; index?: number }
      | undefined;
    if (opts.splitDirection) {
      const referencePanel = opts.referenceNoteId
        ? `note:${opts.referenceNoteId}`
        : dock.activePanel?.id;
      if (referencePanel) {
        position = { referencePanel, direction: opts.splitDirection };
      }
    } else {
      const target = lastActiveGroup ?? dock.activeGroup ?? null;
      if (target) position = { referenceGroup: target };
      if (target && preview) {
        replacedPreview = target.panels.find((panel) =>
          previewNotes.has(noteIdOf(panel) ?? '')
        );
        if (replacedPreview) {
          position = {
            referenceGroup: target,
            index: target.panels.indexOf(replacedPreview)
          };
        }
      }
    }

    const panel = dock.addPanel({
      id: `note:${id}`,
      component: componentForNoteKind(note.note_kind),
      title: note.title,
      params: { noteId: id, noteKind: note.note_kind },
      ...(position ? { position } : {}),
      ...(opts.background ? { inactive: true } : {})
    });

    openPanels.set(id, panel);
    openPanelCount = openPanels.size;
    if (preview) previewNotes.add(id);
    // Closed after the new tab is in, so the group never empties and goes.
    replacedPreview?.api.close();
    if (!opts.background) setActiveNote(id);
  }

  /**
   * Tag the document body for the duration of a dockview tab/group drag,
   * so CSS in app.css can disable pointer events inside freeform canvases.
   * Idempotent — `add`/`remove` on a classList is safe to call repeatedly.
   * See the comment in setupDockview() above for why this exists.
   */
  function markDragging() {
    document.body.classList.add('dv-tab-dragging');
    // Start pinning the pointer-drag ghost to the tab strip (see
    // dockview-tab-drag-pin.ts). Idempotent.
    startTabDragPin();
  }
  function clearDragging() {
    document.body.classList.remove('dv-tab-dragging');
    stopTabDragPin();
    pointerDraggedPanel = null;
    pointerTabDropTarget = null;
    dragPointerId = null;
  }

  function isDragPointer(event: PointerEvent): boolean {
    return dragPointerId === null || event.pointerId === dragPointerId;
  }

  function findDockGroupForElement(el: Element): DockviewGroupPanel | null {
    return (
      dock?.groups.find((group) => {
        const element = group.element as HTMLElement | undefined;
        return !!element?.contains(el);
      }) ?? null
    );
  }

  function tabElementForPanel(
    group: DockviewGroupPanel,
    panelId: string
  ): HTMLElement | null {
    const escapedId = CSS.escape(panelId);
    return (
      group.element
        .querySelector<HTMLElement>(`[data-dock-panel-id="${escapedId}"]`)
        ?.closest<HTMLElement>('.dv-tab') ?? null
    );
  }

  function updatePointerTabDropTarget(event: PointerEvent) {
    if (!dock || !pointerDraggedPanel || !isDragPointer(event)) return;
    const strip = document
      .elementFromPoint(event.clientX, event.clientY)
      ?.closest<HTMLElement>('.dv-tabs-and-actions-container');
    if (!strip) {
      pointerTabDropTarget = null;
      return;
    }

    const group = findDockGroupForElement(strip);
    if (!group || group.locked) {
      pointerTabDropTarget = null;
      return;
    }

    const panels = group.panels;
    let insertionIndex = panels.length;
    for (let i = 0; i < panels.length; i += 1) {
      const tab = tabElementForPanel(group, panels[i].id);
      if (!tab) continue;
      const rect = tab.getBoundingClientRect();
      if (event.clientX < rect.left + rect.width / 2) {
        insertionIndex = i;
        break;
      }
    }

    const sourceIndex =
      pointerDraggedPanel.group === group
        ? panels.findIndex((panel) => panel.id === pointerDraggedPanel?.id)
        : -1;
    const adjustedIndex =
      sourceIndex !== -1 && sourceIndex < insertionIndex
        ? insertionIndex - 1
        : insertionIndex;
    pointerTabDropTarget = { group, index: adjustedIndex };
  }

  function commitPointerTabDrop() {
    const panel = pointerDraggedPanel;
    const target = pointerTabDropTarget;
    if (!panel || !target) return;

    // Dockview's pointer backend can route pointerup to the tab under the
    // cursor instead of the smooth tab-list gap. Let it finish first, then
    // correct the panel into the gap we tracked from pointermove.
    setTimeout(() => {
      if (!dock?.getPanel(panel.id)) return;
      const currentIndex = target.group.panels.findIndex(
        (p) => p.id === panel.id
      );
      if (panel.group === target.group && currentIndex === target.index) return;
      panel.api.moveTo({
        group: target.group,
        index: target.index
      });
    }, 0);
  }

  function handlePointerDragEnd(event: PointerEvent) {
    if (!isDragPointer(event)) return;
    commitPointerTabDrop();
    clearDragging();
  }

  /** A cancelled drag leaves the tabs where they were. Dockview cancels on
   *  the same events (see patches/dockview-core). */
  function cancelPointerDrag(event: PointerEvent) {
    if (isDragPointer(event)) clearDragging();
  }

  function cancelDragOnEscape(event: KeyboardEvent) {
    if (event.key === 'Escape' && pointerDraggedPanel) clearDragging();
  }

  async function openTrayCreatedNote(id: string) {
    await loadTree();
    scheduleTrayCreateSync(id);
    // Restoring the saved layout would replace a panel opened before it.
    if (!layoutPersistenceReady) {
      pendingTrayNotes.push(id);
      return;
    }
    await openNote(id);
  }

  function scheduleTrayCreateSync(id: string) {
    void (async () => {
      try {
        await runSync();
        if (!tree.notesById[id]?.pushed) {
          await runSync();
        }
      } catch (err) {
        console.debug('[tray] post-create sync failed', err);
      }
    })();
  }

  /**
   * Reposition the tabs-overflow popup so it appears under whichever
   * chevron was just clicked, rather than at the top-right of the
   * dockview root.
   *
   * Why: dockview's popover service writes inline `top` / `left` to the
   * cursor click coordinate, and our CSS in app.css overrides that with
   * a `top: 40px; right: 0 !important;` fallback that pins to the
   * dockview root — fine for a single group, broken for split-pane
   * layouts where each group has its own chevron. This handler reads
   * the clicked chevron's bounding rect, then writes the popup
   * wrapper's `top` / `right` (relative to the popover anchor's
   * containing block) so it sits flush under the originating chevron.
   *
   * Inline styles set with `!important` beat CSS `!important` (inline
   * specificity wins ties at the same importance level), which is what
   * lets this overwrite the CSS fallback.
   *
   * Returns true if the popup was found and repositioned, so the caller
   * can retry on rAF if dockview hadn't yet committed the popup to the
   * DOM by the time our bubble-phase listener fired (synchronous path
   * usually works because dockview's own listener — closer to the
   * chevron — runs first and creates the popup before we bubble up).
   */
  function repositionOverflowPopup(chevron: HTMLElement): boolean {
    const popup = chevron.ownerDocument.querySelector(
      '.dv-tabs-overflow-container'
    );
    if (!popup) return false;
    // The popup wrapper is the popup's parent — dockview's popover
    // service positions THAT element, not the popup container itself.
    const wrapper = popup.parentElement as HTMLElement | null;
    if (!wrapper) return false;
    const anchor = wrapper.parentElement;
    if (!anchor) return false;
    const anchorRect = anchor.getBoundingClientRect();
    const chevronRect = chevron.getBoundingClientRect();
    wrapper.style.setProperty(
      'top',
      `${chevronRect.bottom - anchorRect.top}px`,
      'important'
    );
    wrapper.style.setProperty('left', 'auto', 'important');
    wrapper.style.setProperty(
      'right',
      `${anchorRect.right - chevronRect.right}px`,
      'important'
    );
    return true;
  }

  /**
   * Was the overflow popup already in the DOM at the moment a chevron
   * pointerdown fired? Set by `handleChevronPointerDown` and read by
   * `handleChevronClick` to decide between "first click → open" and
   * "second click on the same chevron → toggle close".
   *
   * We have to sample at pointerdown rather than at click because
   * dockview's popupService installs a window-level pointerdown listener
   * that auto-closes the popup on outside clicks (the chevron is
   * outside the popup's DOM subtree, so it counts as "outside"). By
   * click time the popup is usually already gone, making it impossible
   * to tell apart "user is opening for the first time" from "user just
   * closed via the auto-close and we should NOT reopen".
   */
  let popupOpenAtChevronPointerdown = false;

  function handleChevronPointerDown(e: PointerEvent) {
    const target = e.target;
    if (!(target instanceof Element)) return;
    const chevron = target.closest('.dv-tabs-overflow-dropdown-default');
    if (!chevron) return;
    popupOpenAtChevronPointerdown = !!chevron.ownerDocument.querySelector(
      '.dv-tabs-overflow-container'
    );
  }

  function handleChevronClick(e: MouseEvent) {
    const target = e.target;
    if (!(target instanceof Element)) return;
    const chevron = target.closest(
      '.dv-tabs-overflow-dropdown-default'
    ) as HTMLElement | null;
    if (!chevron) return;

    if (popupOpenAtChevronPointerdown) {
      // Toggle-close path. Two cases land here:
      //   - Normal: popupService's outside-pointerdown handler already
      //     removed the popup when the chevron was pressed. We just
      //     need to stop dockview's click handler (registered in bubble
      //     phase on the dropdown root) from reopening it. We listen in
      //     CAPTURE phase on dockHost so this stopImmediatePropagation
      //     fires before dockview's listener can run.
      //   - Within the 200ms grace window after open: popupService
      //     suppresses its own pointerdown close, so the popup is still
      //     in the DOM. Force-remove the wrapper ourselves; dockview's
      //     bookkeeping (_active + its window-level listeners) get
      //     reconciled on the next chevron click via close()'s
      //     null-safe early return path.
      e.stopImmediatePropagation();
      const stillOpen = chevron.ownerDocument.querySelector(
        '.dv-tabs-overflow-container'
      );
      stillOpen?.parentElement?.remove();
      popupOpenAtChevronPointerdown = false;
      return;
    }

    // Open path. We're in capture phase, so dockview's click handler
    // (target/bubble) hasn't fired yet — the popup isn't in the DOM
    // and a synchronous reposition would no-op. Defer to rAF so the
    // reposition reads the just-created wrapper after dockview's
    // listener runs.
    requestAnimationFrame(() => repositionOverflowPopup(chevron));
  }

  function dockPanelIdFromTabEventTarget(
    target: EventTarget | null
  ): string | null {
    if (!(target instanceof Element)) return null;
    const metadata =
      target.closest<HTMLElement>('[data-dock-panel-id]') ??
      target
        .closest('.dv-tab')
        ?.querySelector<HTMLElement>('[data-dock-panel-id]');
    return metadata?.dataset.dockPanelId ?? null;
  }

  function handleDockTabMiddlePointerDown(event: PointerEvent) {
    if (event.button !== 1) return;
    if (!dockPanelIdFromTabEventTarget(event.target)) return;
    event.preventDefault();
    event.stopImmediatePropagation();
  }

  function handleDockTabDoubleClick(event: MouseEvent) {
    const panelId = dockPanelIdFromTabEventTarget(event.target);
    const panel = panelId ? dock?.getPanel(panelId) : undefined;
    if (panel) pinNote(noteIdOf(panel));
  }

  function handleDockTabAuxClick(event: MouseEvent) {
    if (event.button !== 1) return;
    const panelId = dockPanelIdFromTabEventTarget(event.target);
    if (!panelId) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    dock?.getPanel(panelId)?.api.close();
  }

  // If the left sidebar starts closed — or the user closes it before the tree
  // finishes loading — FileExplorer is unmounted and will not signal readiness,
  // so release Dockview as soon as the tree load settles.
  $effect(() => {
    if (!ui.leftSidebarOpen && tree.ready) {
      markStartupShellReady();
    }
  });

  onMount(() => {
    const stopCloseFlush = onAppClose(persistLayout);
    // Load the tree independently of the dockview bootstrap. The two used to
    // be coupled (loadTree lived inside setupDockview), so any failure or
    // early-return in the UI setup — e.g. a flaky `import('dockview')`
    // during a Vite dev rebuild — left the sidebar stuck on "Loading…"
    // forever. Data loading must not be hostage to UI bootstrap.
    void ensureTreeLoaded();
    // Wait for the file tree's first frame before importing dockview so its
    // chunk and initialization do not compete with the sidebar's first paint.
    void startupShellReady()
      .then(() => tick())
      .then(setupDockview)
      .catch((err) => console.error('[layout] setupDockview failed', err));
    const onResize = () => {};
    window.addEventListener('resize', onResize);
    // Wikilink clicks (inside an editor) and any other intent source
    // dispatch through the open-note bus rather than prop-drilling up
    // here. Unsubscribed on unmount so a stale handler from a
    // re-mounted layout doesn't double-open a note.
    const unsub = subscribeOpenNoteRequest((id, { preview }) => {
      void openNote(id, { preview });
    });
    const stopFolders = subscribeShowFolder(async (id) => {
      if (!ui.leftSidebarOpen) await toggleLeftSidebar();
      await tick();
      fileExplorer?.showFolder(id);
    });
    const stopTabViews = onOpenTabView(openTabViewPanel);
    const stopCopies = onNotesReplaced(carryOnInCopies);
    // The note waits in Rust: this window may have been loading when it was
    // made, as after the worker unloaded it.
    const openCreatedNotes = () =>
      takeCreatedNotes().then(
        (ids) => ids.forEach((id) => void openTrayCreatedNote(id)),
        (err) => console.warn('[tray] created notes unavailable', err)
      );
    const trayUnlisten = listen(TauriEventName.TrayNoteCreated, () => {
      void openCreatedNotes();
    });
    void trayUnlisten.then(openCreatedNotes, () => {});
    const showAppUnlisten = listen(TauriEventName.ShowApp, () => {
      void focusMainWindow();
    });
    // Note windows ask here instead of opening a window themselves.
    const noteWindowUnlisten = listen(
      TauriEventName.NoteWindowRequested,
      ({ noteId, notice }) => void openInNewWindow(noteId, notice),
      { thisWindow: true }
    );

    // Cleanup the dv-tab-dragging body class on every drag termination:
    //   - `dragend` fires on the source element after a successful drop
    //     OR a cancellation (Esc, drop outside any target). useCapture
    //     ensures we run before any inner listener can stopPropagation.
    //   - `drop` is a belt-and-braces fallback — some browsers fire drop
    //     just before dragend, and if anything ever did stopPropagation on
    //     dragend we still want the class gone.
    window.addEventListener('dragend', clearDragging, true);
    window.addEventListener('drop', clearDragging, true);
    // Files dragged in from the OS: editors and the file tree take what they
    // declare (see $lib/file-drop); a PDF dropped anywhere else becomes a
    // note at the vault root. It opens behind an editor that took part of the
    // same drop: Excalidraw sizes a dropped image by its canvas, and gives it
    // no size at all if the canvas is hidden before the image has loaded.
    const removeFileDropRouter = installFileDropRouter(window, {
      importPdfs: (files, alongsideZone) =>
        void importPdfs(files, null, (id) =>
          openNote(id, { background: alongsideZone })
        ),
      onUnusable: () =>
        pushToast(tUi('fileDrop.unsupported'), { variant: 'error' })
    });
    // Pointer drags (dndStrategy: 'pointer') don't emit a DOM `dragend`/`drop`,
    // so the drag ends on the dragging pointer's pointerup, and is cancelled
    // by its pointercancel, Escape, or the window losing focus.
    window.addEventListener('pointermove', updatePointerTabDropTarget, true);
    window.addEventListener('pointerup', handlePointerDragEnd, true);
    window.addEventListener('pointercancel', cancelPointerDrag, true);
    window.addEventListener('keydown', cancelDragOnEscape, true);
    window.addEventListener('blur', clearDragging);

    // Reposition the tabs-overflow popup relative to whichever chevron
    // was clicked, AND give the chevron click toggle-close semantics —
    // see handleChevronClick() / repositionOverflowPopup() for the full
    // explanation.
    //
    // Both listeners are delegated on dockHost so they catch every
    // chevron, including ones added later via splits. The bind:this for
    // dockHost has already resolved by the time onMount runs, so no
    // need to defer through tick().
    //
    // Capture phase on both is what lets us:
    //   - sample popup state at pointerdown BEFORE popupService's own
    //     window-level pointerdown listener (bubble phase) removes it.
    //   - stop dockview's click handler (bubble phase on the dropdown
    //     root) with stopImmediatePropagation on the toggle-close path.
    dockHost?.addEventListener('pointerdown', handleChevronPointerDown, true);
    dockHost?.addEventListener(
      'pointerdown',
      handleDockTabMiddlePointerDown,
      true
    );
    dockHost?.addEventListener('auxclick', handleDockTabAuxClick, true);
    dockHost?.addEventListener('dblclick', handleDockTabDoubleClick);
    dockHost?.addEventListener('click', handleChevronClick, true);

    return () => {
      window.removeEventListener('resize', onResize);
      window.removeEventListener('dragend', clearDragging, true);
      window.removeEventListener('drop', clearDragging, true);
      removeFileDropRouter();
      window.removeEventListener(
        'pointermove',
        updatePointerTabDropTarget,
        true
      );
      window.removeEventListener('pointerup', handlePointerDragEnd, true);
      window.removeEventListener('pointercancel', cancelPointerDrag, true);
      window.removeEventListener('keydown', cancelDragOnEscape, true);
      window.removeEventListener('blur', clearDragging);
      dockHost?.removeEventListener(
        'pointerdown',
        handleChevronPointerDown,
        true
      );
      dockHost?.removeEventListener(
        'pointerdown',
        handleDockTabMiddlePointerDown,
        true
      );
      dockHost?.removeEventListener('auxclick', handleDockTabAuxClick, true);
      dockHost?.removeEventListener('dblclick', handleDockTabDoubleClick);
      dockHost?.removeEventListener('click', handleChevronClick, true);
      // Defensive — if we unmount mid-drag (HMR, route change), don't
      // leave the class stuck on <body>.
      clearDragging();
      stopCloseFlush();
      unsub();
      stopTabViews();
      stopFolders();
      stopCopies();
      void trayUnlisten.then((unlisten) => unlisten());
      void showAppUnlisten.then((unlisten) => unlisten());
      void noteWindowUnlisten.then((unlisten) => unlisten());
    };
  });

  /** The last edited notes, offered on the empty workspace. */
  const recentNotes = $derived.by(() => {
    if (!layoutReady || openPanelCount + viewPanelCount !== 0) return [];
    void tree.modifiedVersion;
    const top: (typeof tree.notesById)[string][] = [];
    for (const note of Object.values(tree.notesById)) {
      if (!tree.isLive(note.id)) continue;
      if (top.length === 6 && note.modified <= top[5].modified) continue;
      let i = top.length;
      while (i > 0 && note.modified > top[i - 1].modified) i -= 1;
      top.splice(i, 0, note);
      if (top.length > 6) top.pop();
    }
    return top;
  });
  const vaultEmpty = $derived(recentNotes.length === 0);

  // Same path as the New Markdown note hotkey: a note at the vault root.
  function createNote() {
    void import('$lib/hotkeys/create-root-note')
      .then(({ createRootNote }) => createRootNote('markdown'))
      .catch((err) => console.error('[desktop] failed to create note', err));
  }

  onDestroy(() => {
    if (saveLayoutTimer) clearTimeout(saveLayoutTimer);
    dock?.clear();
  });

  $effect(() => {
    void ui.leftSidebarOpen;
    void rightSidebarShown();
    void ui.leftSidebarWidth;
    void ui.rightSidebarWidth;
    if (!dockHost) return;
    requestAnimationFrame(() => {
      window.dispatchEvent(new Event('resize'));
    });
  });

  $effect(() => {
    dock?.updateOptions({ theme: dockviewTheme });
  });

  // Keep open editor tab titles in sync with the file tree. This catches
  // remote renames pulled by `sync_now` (where the title in tree.notesById
  // changes under the still-open tab) as well as local renames triggered
  // from the file tree's context menu. The effect only reads the titles of
  // notes that have a tab, so it re-runs when a tab opens or closes:
  // otherwise a run before the first tab opened would track no title at all.
  $effect(() => {
    void openPanelCount;
    for (const [noteId, panel] of openPanels) {
      const note = tree.notesById[noteId];
      if (note) panel.api.setTitle(note.title);
    }
  });

  // Dockview names a tab's close button when it draws the title, so a new
  // language needs it named again.
  $effect(() => {
    void i18n.bundle;
    const { closeTab } = dockviewMessages();
    for (const { title, view } of dock?.panels ?? []) {
      if (!title) continue;
      view.tab.element
        .querySelector('.dv-default-tab-action')
        ?.setAttribute('aria-label', closeTab!(title));
    }
  });

  // A tab view closes when its plugin is off, or no longer has the view. A
  // plugin that isn't registered may still be loading, so its tab stays.
  $effect(() => {
    void viewPanelCount;
    const closing: IDockviewPanel[] = [];
    for (const panel of viewPanels.values()) {
      const { pluginId, viewId } = panel.params as ViewParams;
      if (!pluginId || !viewId || !pluginById(pluginId)) continue;
      const title = tabViewTitle(pluginId, viewId);
      if (title === null) closing.push(panel);
      else panel.api.setTitle(title);
    }
    for (const panel of closing) panel.api.close();
  });

  $effect(() => {
    void openPanelCount;
    for (const [noteId, panel] of openPanels) {
      panel.view.tab.element.classList.toggle(
        'preview-tab',
        previewNotes.has(noteId)
      );
    }
  });

  // A preview tab the user edits stays open as a normal tab.
  $effect(() => {
    for (const noteId of previewNotes) {
      const { savingState } = getNoteStatus(noteId);
      const saving = savingState === 'pending' || savingState === 'saving';
      if (saving && touchedPreviewNotes.has(noteId)) pinNote(noteId);
    }
  });

  $effect(() => {
    if (!previewTabsEnabled) previewNotes.clear();
  });

  // Notes whose tab was open while they were outside the trash. A note
  // opened from the trash view is never in here, so its tab stays.
  const openedOutsideTrash = new Set<string>();

  // Close dock panels whose backing note has been removed from the tree.
  // Covers the local permanent-delete paths (purgeMany and
  // emptyTrash take the rows out of the tree) and remote pulls (`runSync`
  // reloads the tree after sync, so a peer's hard-delete propagates the same
  // way).
  // A note that moves into the trash, by itself or with its folder, closes
  // its tab as well.
  // Only the open tabs' notes are read, so a vault of any size costs the
  // same; the tab count dependency re-runs it as tabs open and close.
  // Collect first, then call removePanel — the onDidRemovePanel handler
  // mutates openPanels and we don't want to iterate it while it changes.
  $effect(() => {
    // Read the reactive state FIRST — an early `if (!dock) return` would
    // short-circuit before this read on the first run (dock is set
    // asynchronously inside setupDockview), and Svelte 5 would record no
    // dependency, so the effect would never re-run.
    const notes = tree.notesById;
    const ready = tree.ready;
    void openPanelCount;
    if (!dock || !ready) return;
    const stale: { noteId: string; panel: IDockviewPanel }[] = [];
    for (const noteId of openedOutsideTrash) {
      if (!openPanels.has(noteId)) openedOutsideTrash.delete(noteId);
    }
    for (const [noteId, panel] of openPanels) {
      const note = notes[noteId];
      // A note kept as a copy: its tab moves there, see carryOnInCopies.
      if (!note && currentNoteId(noteId) !== noteId) continue;
      if (!note) {
        stale.push({ noteId, panel });
        continue;
      }
      if (tree.isLive(noteId)) {
        openedOutsideTrash.add(noteId);
      } else if (openedOutsideTrash.has(noteId)) {
        openedOutsideTrash.delete(noteId);
        stale.push({ noteId, panel });
      }
    }
    for (const { noteId, panel } of stale) {
      try {
        panel.api.close();
        openPanels.delete(noteId);
      } catch (err) {
        console.warn('[layout] purge-close failed', noteId, err);
      }
    }
  });

  // Adapter functions handed to FileExplorer.
  const onOpenNote = (id: string) => {
    void openNote(id);
  };
  const onPreviewNote = (id: string) => void openNote(id, { preview: true });
  const onOpenNoteRight = (id: string) =>
    void openNote(id, { splitDirection: 'right' });
  const onOpenNoteBelow = (id: string) =>
    void openNote(id, { splitDirection: 'below' });
  // Left undefined in a browser, which drops the menu item: a second tab
  // cannot own the vault, so it could not load the note.
  const onOpenInNewWindow = isTauri()
    ? (id: string) => void openInNewWindow(id)
    : undefined;

  /**
   * Open a note in a window of its own. Every window's request ends up
   * here (see `requestNoteWindow`), because only this window can see the
   * note's tab: it moves into the new window, as its own pop-out button
   * does. Left behind, it would be a second editor on the note that never
   * sees the window's edits and saves over them. `openNoteWindow` focuses
   * the note's window instead when it already has one.
   */
  async function openInNewWindow(id: string, notice?: NoteWindowNotice) {
    // Another window may have just created it, before this tree knew.
    if (!tree.notesById[id]) await loadTree();
    const note = tree.notesById[id];
    if (!note) return;
    const panel = openPanels.get(id);
    if (panel && dock) {
      panel.api.setActive();
      await openNoteWindow(note.id, note.title, panel.group, dock, notice);
      return;
    }
    await openNoteWindow(note.id, note.title, null, null, notice);
  }
</script>

<div data-app-shell class="desktop-shell flex h-full w-full flex-col">
  <TopBar />

  <div class="flex min-h-0 flex-1">
    {#if ui.leftSidebarOpen}
      <div
        class="shrink-0 border-r border-border bg-surface-0"
        style="width: {ui.leftSidebarWidth}px;"
      >
        <FileExplorer
          bind:this={fileExplorer}
          source={desktopNoteSource.active}
          onSourceChange={setDesktopNoteSource}
          {onOpenNote}
          {onPreviewNote}
          {onOpenNoteRight}
          {onOpenNoteBelow}
          {onOpenInNewWindow}
        />
      </div>
      <ResizeHandle
        side="left"
        value={ui.leftSidebarWidth}
        min={245}
        max={500}
        onChange={previewLeftSidebarWidth}
        onCommit={setLeftSidebarWidth}
      />
    {/if}

    <main class="min-w-0 flex-1">
      <div class="relative h-full w-full">
        <div
          bind:this={dockHost}
          class="dockview-theme-bridge h-full w-full"
        ></div>
        {#if layoutReady && openPanelCount + viewPanelCount === 0 && !(vaultEmpty && notesUnread())}
          <!-- z-10 lifts it over dockview's watermark (absolute, z-index 1),
               which otherwise swallows every click. -->
          <div
            class="pointer-events-none absolute inset-0 z-10 flex items-center justify-center p-6"
          >
            <section
              class="pointer-events-auto flex max-w-md flex-col items-center px-6 py-7 text-center"
            >
              <div
                class="flex size-14 items-center justify-center rounded-2xl bg-accent-brand/15 text-accent-brand"
              >
                <FileText class="size-7" />
              </div>
              <h2 class="mt-4 text-lg font-semibold">
                {tUi('desktop.emptyState.title')}
              </h2>
              <p class="mt-2 text-sm text-muted-foreground">
                {tUi(
                  vaultEmpty
                    ? 'desktop.emptyState.noNotes'
                    : 'desktop.emptyState.message'
                )}
              </p>
              <!-- The ways out of an empty workspace, so it isn't a dead end. -->
              <div class="mt-5 flex justify-center gap-2">
                <Button
                  size="sm"
                  onclick={createNote}
                  class="bg-accent-brand text-accent-brand-foreground hover:bg-accent-brand/90"
                >
                  <FilePlus class="size-4" />
                  {tUi('fileTree.newNote')}
                </Button>
                {#if !vaultEmpty}
                  <Button
                    size="sm"
                    variant="outline"
                    onclick={() => openSearch()}
                  >
                    <Search class="size-4" />
                    {tUi('search.open')}
                  </Button>
                {/if}
              </div>
              {#if recentNotes.length > 0}
                <div class="mt-8 w-80 text-left">
                  <h3
                    class="px-2 text-[11px] font-medium uppercase tracking-wider text-muted-foreground"
                  >
                    {tUi('desktop.emptyState.recent')}
                  </h3>
                  <ul class="mt-2 flex flex-col">
                    {#each recentNotes as note (note.id)}
                      {@const folder = note.parent_collection_id
                        ? tree.collectionsById[note.parent_collection_id]?.name
                        : undefined}
                      <li>
                        <button
                          type="button"
                          class="flex h-8 w-full items-center gap-2 rounded-md px-2 text-left text-sm transition-colors hover:bg-accent"
                          onclick={() =>
                            requestOpenNote(note.id, { preview: true })}
                        >
                          <NoteKindIcon
                            kind={note.note_kind}
                            class="size-4 shrink-0 text-muted-foreground"
                          />
                          <span class="min-w-0 flex-1 truncate"
                            >{note.title}</span
                          >
                          {#if folder}<span
                              class="max-w-28 shrink-0 truncate text-xs text-muted-foreground"
                              >{folder}</span
                            >{/if}
                        </button>
                      </li>
                    {/each}
                  </ul>
                </div>
              {/if}
            </section>
          </div>
        {/if}
      </div>
    </main>

    {#if rightSidebarShown()}
      <ResizeHandle
        side="right"
        value={ui.rightSidebarWidth}
        min={200}
        max={500}
        onChange={previewRightSidebarWidth}
        onCommit={setRightSidebarWidth}
      />
      <div
        class="shrink-0 border-l border-border"
        style="width: {ui.rightSidebarWidth}px;"
      >
        <LazyNoteSidebar onClose={toggleRightSidebar} />
      </div>
    {/if}
  </div>
</div>

<LazySettingsDialog />
