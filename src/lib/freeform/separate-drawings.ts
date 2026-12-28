/**
 * Keeps what the user does in one drawing out of the others.
 *
 * Several drawings can be mounted at once, side by side or in hidden tabs, and
 * Excalidraw is written for one per page. Some of its listeners and state are
 * shared by all of them. See also "Clear canvas" in CanvasMenu.tsx.
 */

import { CaptureUpdateAction, isLinearElement } from '@excalidraw/excalidraw';
import type { ExcalidrawImperativeAPI } from '@excalidraw/excalidraw/types';
import { flushSync } from 'react-dom';

/** The drawing that got the last press or key. */
let inUse: HTMLElement | null = null;

export function keepOutOtherDrawings(
  root: HTMLElement,
  api: ExcalidrawImperativeAPI
): () => void {
  // Each listener below runs before Excalidraw's own for the same event, and
  // flushSync gives that one the state set here.

  // The eye dropper opens in every drawing. Its colour goes to the one that
  // opened it, but holding the button down over another one previews it on what
  // is selected there, and that stays. Letting go still picks the colour.
  const onUse = (event: Event) => {
    const onEyeDropper =
      event.target instanceof Element &&
      event.target.closest('.excalidraw-eye-dropper-backdrop');
    if (!onEyeDropper) inUse = root;
    else if (event.type === 'pointerdown' && inUse !== root)
      event.stopPropagation();
  };

  // Excalidraw puts its dialogs at the end of the page, not in the drawing.
  const isOutside = (target: EventTarget | null) =>
    !(target instanceof Element) ||
    (!root.contains(target) &&
      !(inUse === root && target.closest('body > .excalidraw')));

  // Every drawing hears an arrow key let go anywhere in the app and binds its
  // selected arrows anew. That is a change with a higher version, which is
  // saved and can win over a real change from another device. With nothing
  // selected there is nothing to bind.
  const onKeyUp = (event: KeyboardEvent) => {
    if (!event.key.startsWith('Arrow') || !isOutside(event.target)) return;
    const { selectedElementIds } = api.getAppState();
    const bindsAgain = api
      .getSceneElements()
      .some((el) => selectedElementIds[el.id] && isLinearElement(el));
    if (!bindsAgain) return;
    flushSync(() =>
      api.updateScene({
        appState: {
          selectedElementIds: {},
          selectedGroupIds: {},
          selectedLinearElement: null
        },
        captureUpdate: CaptureUpdateAction.NEVER
      })
    );
  };

  // "Link to object" sets the link on Enter anywhere in the app while its
  // picker is open. Closing the picker first leaves the object as it is.
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key !== 'Enter' || !isOutside(event.target)) return;
    if (api.getAppState().openDialog?.name !== 'elementLinkSelector') return;
    flushSync(() =>
      api.updateScene({
        appState: { openDialog: null },
        captureUpdate: CaptureUpdateAction.NEVER
      })
    );
  };

  root.addEventListener('pointerdown', onUse, true);
  root.addEventListener('keydown', onUse, true);
  window.addEventListener('keyup', onKeyUp, true);
  window.addEventListener('keydown', onKeyDown, true);
  return () => {
    root.removeEventListener('pointerdown', onUse, true);
    root.removeEventListener('keydown', onUse, true);
    window.removeEventListener('keyup', onKeyUp, true);
    window.removeEventListener('keydown', onKeyDown, true);
    if (inUse === root) inUse = null;
  };
}
