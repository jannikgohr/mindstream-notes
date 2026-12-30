/**
 * The menu of a drawing, with a "Clear canvas" that asks in the app's own
 * dialog.
 *
 * Excalidraw keeps "the clear dialog is open" once per page. With several
 * drawings open, each shows its own dialog, one on top of the other, and
 * Confirm empties the drawing that opened last. So neither its menu item nor
 * its Ctrl/Cmd+Delete may open that dialog.
 */

import {
  CaptureUpdateAction,
  MainMenu,
  newElementWith,
  restoreAppState,
  useI18n
} from '@excalidraw/excalidraw';
import type { ExcalidrawImperativeAPI } from '@excalidraw/excalidraw/types';
import { useCallback, useEffect, useRef, type RefObject } from 'react';
import { confirm } from '$lib/components/confirm-dialog.svelte';
import { isMac } from '$lib/hotkeys/platform';

/** Leaves the drawing as Excalidraw's own command does. */
function clearCanvas(api: ExcalidrawImperativeAPI): void {
  const elements = api
    .getSceneElementsIncludingDeleted()
    .map((element) => newElementWith(element, { isDeleted: true }));
  const {
    name,
    theme,
    penMode,
    penDetected,
    exportBackground,
    exportEmbedScene,
    gridSize,
    gridStep,
    gridModeEnabled,
    stats,
    pasteDialog,
    activeTool
  } = api.getAppState();

  // Undo skips an element that changed since the last undo step, such as one
  // moved with the arrow keys, if it is still in the scene here. Emptying the
  // scene first brings those back too.
  api.updateScene({
    elements: [],
    captureUpdate: CaptureUpdateAction.EVENTUALLY
  });
  api.updateScene({
    elements,
    appState: {
      ...restoreAppState(null, null),
      name,
      theme,
      penMode,
      penDetected,
      exportBackground,
      exportEmbedScene,
      gridSize,
      gridStep,
      gridModeEnabled,
      stats,
      pasteDialog,
      activeTool:
        activeTool.type === 'image'
          ? { ...activeTool, type: 'selection' }
          : activeTool
    },
    captureUpdate: CaptureUpdateAction.IMMEDIATELY
  });
}

/** Must stay inside `<Excalidraw>`, whose language it reads. */
export default function CanvasMenu({
  apiRef,
  focusCanvas,
  keepThenClear
}: {
  apiRef: RefObject<ExcalidrawImperativeAPI | null>;
  focusCanvas: () => void;
  keepThenClear: (clear: () => boolean) => Promise<void>;
}) {
  const { t } = useI18n();
  const asking = useRef(false);

  const askToClear = useCallback(async () => {
    if (asking.current) return;
    asking.current = true;
    try {
      const confirmed = await confirm({
        title: t('clearCanvasDialog.title'),
        message: t('alerts.clearReset'),
        confirmLabel: t('buttons.confirm'),
        cancelLabel: t('buttons.cancel'),
        destructive: true
      });
      // The note may have been closed or put in the trash meanwhile, and again
      // while its version is stored.
      const api = apiRef.current;
      if (!api) return;
      const clear = () => {
        if (apiRef.current !== api || api.getAppState().viewModeEnabled)
          return false;
        clearCanvas(api);
        return true;
      };
      focusCanvas();
      if (!confirmed || api.getAppState().viewModeEnabled) return;
      if (api.getSceneElements().length) await keepThenClear(clear);
      else clear();
    } finally {
      asking.current = false;
    }
  }, [t, apiRef, focusCanvas, keepThenClear]);

  useEffect(() => {
    // An action with a matching key runs before Excalidraw opens its dialog.
    apiRef.current?.registerAction({
      name: 'clearCanvas',
      label: 'labels.clearCanvas',
      trackEvent: false,
      keyTest: (event) =>
        (isMac() ? event.metaKey : event.ctrlKey) &&
        (event.key === 'Backspace' || event.key === 'Delete'),
      perform: () => {
        void askToClear();
        return false;
      }
    });
  }, [apiRef, askToClear]);

  // Excalidraw's stock menu, minus its "Excalidraw links" group (GitHub, X,
  // Discord), which has no place in a notes app.
  return (
    <MainMenu>
      <MainMenu.DefaultItems.SearchMenu />
      <MainMenu.DefaultItems.Help />
      <ClearCanvasItem apiRef={apiRef} onSelect={askToClear} />
      <MainMenu.Separator />
      <MainMenu.DefaultItems.ChangeCanvasBackground />
    </MainMenu>
  );
}

/** Excalidraw's menu item, with another command behind it. */
function ClearCanvasItem({
  apiRef,
  onSelect
}: {
  apiRef: RefObject<ExcalidrawImperativeAPI | null>;
  onSelect: () => void;
}) {
  const { t } = useI18n();
  const appState = apiRef.current?.getAppState();
  if (
    !appState ||
    appState.viewModeEnabled ||
    appState.openDialog?.name === 'elementLinkSelector'
  )
    return null;
  return (
    <MainMenu.Item
      icon={
        <svg
          aria-hidden="true"
          focusable="false"
          viewBox="0 0 20 20"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.25"
          strokeLinecap="round"
          strokeLinejoin="round"
        >
          <path d="M3.333 5.833h13.334M8.333 9.167v5M11.667 9.167v5M4.167 5.833l.833 10c0 .92.746 1.667 1.667 1.667h6.666c.92 0 1.667-.746 1.667-1.667l.833-10M7.5 5.833v-2.5c0-.46.373-.833.833-.833h3.334c.46 0 .833.373.833.833v2.5" />
        </svg>
      }
      onSelect={onSelect}
      data-testid="clear-canvas-button"
      aria-label={t('clearCanvasDialog.title')}
    >
      {t('clearCanvasDialog.title')}
    </MainMenu.Item>
  );
}
