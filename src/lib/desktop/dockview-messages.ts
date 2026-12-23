import type { DockviewMessages } from 'dockview';
import { tUi, tUiFormat, type UiKey } from '$lib/settings/i18n.svelte';

/**
 * Dockview's screen-reader messages in the current language. Dockview 8.2
 * defines keyboard-move messages too but never calls them, so they stay out.
 */
export function dockviewMessages(): Partial<DockviewMessages> {
  const titled = (key: UiKey) => (title: string) => tUiFormat(key, { title });
  return {
    panelOpened: titled('desktop.dock.panelOpened'),
    panelClosed: titled('desktop.dock.panelClosed'),
    groupMaximized: titled('desktop.dock.groupMaximized'),
    groupRestored: titled('desktop.dock.groupRestored'),
    groupFloated: titled('desktop.dock.groupFloated'),
    groupDocked: titled('desktop.dock.groupDocked'),
    groupPoppedOut: titled('desktop.dock.groupPoppedOut'),
    closeTab: titled('desktop.dock.closeTab'),
    closeTabPlain: () => tUi('desktop.dock.closeTabPlain')
  };
}
