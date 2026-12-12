import type { DockviewMessages } from 'dockview';
import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';

/**
 * Dockview's screen-reader messages in the current language. Dockview 8.2
 * defines keyboard-move messages too but never calls them, so they stay out.
 */
export function dockviewMessages(): Partial<DockviewMessages> {
  const titled = (key: string) => (title: string) =>
    tUiFormat(`desktop.dock.${key}`, { title });
  return {
    panelOpened: titled('panelOpened'),
    panelClosed: titled('panelClosed'),
    groupMaximized: titled('groupMaximized'),
    groupRestored: titled('groupRestored'),
    groupFloated: titled('groupFloated'),
    groupDocked: titled('groupDocked'),
    groupPoppedOut: titled('groupPoppedOut'),
    closeTab: titled('closeTab'),
    closeTabPlain: () => tUi('desktop.dock.closeTabPlain')
  };
}
