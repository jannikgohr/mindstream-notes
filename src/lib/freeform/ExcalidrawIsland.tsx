/**
 * React island that hosts Excalidraw for freeform notes.
 *
 * The Svelte shell owns note loading, Y.Doc persistence, save debounce,
 * and collab sockets. This island owns the Excalidraw component plus the
 * scene snapshot bridge into that Y.Doc.
 */

import './asset-path';
import {
  Excalidraw,
  CaptureUpdateAction,
  languages
} from '@excalidraw/excalidraw';
import '@excalidraw/excalidraw/index.css';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { DragEvent as ReactDragEvent } from 'react';
import type * as Y from 'yjs';
import type {
  AppState,
  ExcalidrawInitialDataState,
  ExcalidrawImperativeAPI
} from '@excalidraw/excalidraw/types';
import type {
  ExcalidrawElement,
  ExcalidrawEmbeddableElement,
  NonDeleted,
  Theme
} from '@excalidraw/excalidraw/element/types';
import {
  bindExcalidrawToLocalYDoc,
  readSceneFromYDoc,
  type BindHandle
} from './excalidraw-yjs';
import { prepareDroppedImage } from './excalidraw-image-drop';
import {
  embedDecision,
  isEmbeddableLink,
  withoutGeneratedHtml
} from './embed-policy';
import EmbedPlaceholder from './EmbedPlaceholder';
import CanvasMenu from './CanvasMenu';
import { keepOutOtherDrawings } from './separate-drawings';
import {
  fileDropZoneFor,
  filesClaimedByZone,
  isReplayedFileDrop,
  replayFileDrop
} from '$lib/file-drop';
import { tUi } from '$lib/settings/i18n.svelte';

export type PenModeSetting = 'auto' | 'always' | 'off';

export interface ExcalidrawIslandProps {
  yDoc: Y.Doc;
  readOnly: boolean;
  noteId: string;
  colorScheme: 'light' | 'dark' | 'system';
  /** The app's interface language, such as `de`. */
  language: string;
  penMode: PenModeSetting;
  reduceMotion: boolean;
  allowedEmbedHosts: readonly string[];
  onAllowEmbedHost: (host: string) => void;
  /** Stores the drawing as a version, then runs `clear`, which returns
   *  whether it still could. */
  keepThenClear: (clear: () => boolean) => Promise<void>;
  /** Gets the storing of every image as it starts. */
  onUpload: (landed: Promise<void>) => void;
  /** Called when an image could not be stored. */
  onImageFailed: () => void;
  /** Surfaces the Excalidraw API up to the Svelte parent, which feeds
   *  it to the excalidraw-room client. Receives null on unmount.
   *  `bridge` is what keeps the document in step with the canvas. */
  onApiReady?: (
    api: ExcalidrawImperativeAPI | null,
    bridge?: BindHandle
  ) => void;
}

function resolveTheme(
  colorScheme: ExcalidrawIslandProps['colorScheme']
): Theme {
  if (colorScheme === 'light' || colorScheme === 'dark') return colorScheme;
  if (
    typeof window !== 'undefined' &&
    window.matchMedia?.('(prefers-color-scheme: dark)').matches
  ) {
    return 'dark';
  }
  return 'light';
}

function useResolvedTheme(
  colorScheme: ExcalidrawIslandProps['colorScheme']
): Theme {
  const [theme, setTheme] = useState<Theme>(() => resolveTheme(colorScheme));
  useEffect(() => {
    setTheme(resolveTheme(colorScheme));
    if (colorScheme !== 'system' || typeof window === 'undefined') return;
    const media = window.matchMedia('(prefers-color-scheme: dark)');
    const onChange = () => setTheme(resolveTheme('system'));
    media.addEventListener('change', onChange);
    return () => media.removeEventListener('change', onChange);
  }, [colorScheme]);
  return theme;
}

function initialDataFor(
  yDoc: Y.Doc,
  theme: Theme,
  readOnly: boolean,
  penMode: PenModeSetting
): ExcalidrawInitialDataState {
  const snapshot = readSceneFromYDoc(yDoc);
  // First-time scenes get a transparent canvas so the freeform-canvas-host
  // (and through it, the dockview panel's --background) shows through.
  // Sidesteps Excalidraw's per-theme color transform on viewBackgroundColor
  // — any concrete color we'd store gets inverted in dark mode and we
  // end up with the opposite shade. Transparent has no color to invert,
  // so the canvas tracks --background automatically as the app theme
  // changes. Once Excalidraw writes appState back to the Y.Doc the
  // string is persisted and never overwritten, so the in-canvas color
  // picker stays authoritative if the user picks something concrete.
  //
  // The conditional spread (rather than a post-hoc mutation) keeps
  // TypeScript happy — `appState` fields on ExcalidrawInitialDataState
  // are typed `readonly`, so we have to fold viewBackgroundColor into
  // the object literal instead of assigning it after construction.
  const seedBackground = !snapshot.appState.viewBackgroundColor
    ? 'transparent'
    : null;
  return {
    type: 'excalidraw',
    version: 2,
    source: 'mindstream-notes',
    elements: withoutGeneratedHtml(snapshot.elements),
    appState: {
      ...snapshot.appState,
      ...(seedBackground ? { viewBackgroundColor: seedBackground } : {}),
      theme,
      viewModeEnabled: readOnly,
      penMode: penMode === 'always' ? true : false
    },
    // Image bytes live in the assets table, so they arrive asynchronously
    // via bindExcalidrawToLocalYDoc -> api.addFiles rather than here.
    scrollToContent: snapshot.elements.length > 0
  };
}

/** Excalidraw names most languages with a region, such as `de-DE`. */
export function excalidrawLangCode(language: string): string {
  return (
    languages.find(
      ({ code }) => code === language || code.startsWith(`${language}-`)
    )?.code ?? 'en'
  );
}

/** Nothing is selected or under way, which is when Excalidraw shows its
 *  "To move canvas" hint for good. app.css hides the hint then: Help lists the
 *  same keys, and the toolbar has the hand tool. */
export function isCanvasIdle(
  elements: readonly ExcalidrawElement[],
  state: AppState
): boolean {
  return (
    state.activeTool.type === 'selection' &&
    !state.selectionElement &&
    !state.editingTextElement &&
    !state.croppingElementId &&
    !(state.openSidebar && state.searchMatches.length) &&
    // An element someone else deleted keeps its entry in the selection.
    !elements.some((el) => !el.isDeleted && state.selectedElementIds[el.id])
  );
}

export default function ExcalidrawIsland({
  yDoc,
  readOnly,
  noteId,
  colorScheme,
  language,
  penMode,
  reduceMotion,
  allowedEmbedHosts,
  onAllowEmbedHost,
  keepThenClear,
  onUpload,
  onImageFailed,
  onApiReady
}: ExcalidrawIslandProps) {
  const rootRef = useRef<HTMLDivElement | null>(null);
  const apiRef = useRef<ExcalidrawImperativeAPI | null>(null);
  const bindRef = useRef<BindHandle | null>(null);
  /** Stays after the drawing closed. Excalidraw goes on with a paste. */
  const pictureComingRef = useRef<BindHandle['pictureComing']>(null);
  const onApiReadyRef = useRef(onApiReady);
  onApiReadyRef.current = onApiReady;
  const onAllowEmbedHostRef = useRef(onAllowEmbedHost);
  onAllowEmbedHostRef.current = onAllowEmbedHost;
  const [apiReady, setApiReady] = useState(false);
  const theme = useResolvedTheme(colorScheme);

  const initialData = useMemo(
    () => initialDataFor(yDoc, theme, readOnly, penMode),
    [yDoc, noteId]
  );

  useEffect(() => {
    return () => {
      bindRef.current?.destroy();
      bindRef.current = null;
      onApiReadyRef.current?.(null);
      apiRef.current = null;
    };
  }, []);

  const handleApi = useCallback(
    (api: ExcalidrawImperativeAPI) => {
      apiRef.current = api;
      bindRef.current?.destroy();
      bindRef.current = bindExcalidrawToLocalYDoc({
        yDoc,
        api,
        noteId,
        onUpload,
        onImageFailed
      });
      pictureComingRef.current = bindRef.current.pictureComing;
      setApiReady(true);
      onApiReadyRef.current?.(api, bindRef.current);
    },
    [yDoc]
  );

  useEffect(() => {
    const api = apiRef.current;
    if (!apiReady || !api) return;
    api.updateScene({
      appState: {
        theme,
        viewModeEnabled: readOnly
      },
      captureUpdate: CaptureUpdateAction.NEVER
    });
  }, [apiReady, theme, readOnly]);

  useEffect(() => {
    const api = apiRef.current;
    if (!apiReady || !api) return;
    api.updateScene({
      appState: {
        penMode: penMode === 'always'
      },
      captureUpdate: CaptureUpdateAction.NEVER
    });
  }, [apiReady, penMode]);

  useEffect(() => {
    if (penMode !== 'auto') return;
    const root = rootRef.current;
    const api = apiRef.current;
    if (!apiReady || !root || !api) return;
    const onPointerDown = (event: PointerEvent) => {
      if (event.pointerType !== 'pen') return;
      if (api.getAppState().penMode) return;
      api.updateScene({
        appState: { penMode: true },
        captureUpdate: CaptureUpdateAction.NEVER
      });
    };
    root.addEventListener('pointerdown', onPointerDown, true);
    return () => root.removeEventListener('pointerdown', onPointerDown, true);
  }, [apiReady, penMode]);

  useEffect(() => {
    const root = rootRef.current;
    const api = apiRef.current;
    if (!apiReady || !root || !api) return;
    return keepOutOtherDrawings(root, api);
  }, [apiReady]);

  const focusCanvas = useCallback(() => {
    rootRef.current?.querySelector<HTMLElement>('.excalidraw')?.focus();
  }, []);

  // Excalidraw renders this result in place of the embed's iframe, falling
  // back to its own iframe on null. Deciding here rather than in
  // validateEmbeddable also covers a link a collaborator changes later:
  // Excalidraw validates each element once, but calls this on every render.
  const renderEmbeddable = useCallback(
    (element: NonDeleted<ExcalidrawEmbeddableElement>, appState: AppState) => {
      const link = element.link ?? '';
      const decision = embedDecision(link, {
        allowedHosts: allowedEmbedHosts,
        sendsReferer: /^https?:$/.test(window.location.protocol)
      });
      if (decision === 'load') return null;
      return (
        <EmbedPlaceholder
          link={link}
          decision={decision}
          clickable={appState.activeTool.type === 'selection'}
          onAllowHost={(host) => onAllowEmbedHostRef.current(host)}
        />
      );
    },
    [allowedEmbedHosts]
  );

  const handleChange = useCallback(
    (elements: readonly ExcalidrawElement[], appState: AppState) => {
      rootRef.current?.toggleAttribute(
        'data-canvas-idle',
        isCanvasIdle(elements, appState)
      );
    },
    []
  );

  const generateIdForFile = useCallback((file: File) => {
    pictureComingRef.current?.(file);
    // Without an id from here Excalidraw makes its own.
    return '';
  }, []);

  const handleDropCapture = useCallback(
    (event: ReactDragEvent<HTMLDivElement>) => {
      const nativeEvent = event.nativeEvent;
      if (isReplayedFileDrop(nativeEvent)) return;

      // The one file this canvas takes from the drop: the same one the window
      // router left to it (see $lib/file-drop), which need not be the first.
      const [file] = filesClaimedByZone(
        Array.from(event.dataTransfer.files),
        fileDropZoneFor(event.target)
      );
      if (!file) return;

      // Excalidraw's drop handler reads the first file only, loads the scene
      // a PNG or SVG export carries instead of inserting the picture, and
      // can't place an image whose MIME type the desktop left blank. Stop the
      // original event and replay a drop of just the prepared file at the
      // same point.
      event.preventDefault();
      event.stopPropagation();
      nativeEvent.stopImmediatePropagation();

      const target = event.target;
      const point = {
        clientX: event.clientX,
        clientY: event.clientY,
        screenX: event.screenX,
        screenY: event.screenY
      };

      void prepareDroppedImage(file)
        .then((image) => {
          if (
            !(target instanceof Element) ||
            !rootRef.current?.contains(target)
          ) {
            return;
          }
          replayFileDrop(target, [image], point);
        })
        .catch((error) => {
          console.error('[freeform-drop] image preparation failed', error);
          apiRef.current?.setToast({
            message: tUi('fileDrop.imageFailed'),
            closable: true,
            duration: 5000
          });
        });
    },
    []
  );

  return (
    <div
      ref={rootRef}
      data-canvas-idle=""
      onDropCapture={handleDropCapture}
      className={`freeform-excalidraw-host${reduceMotion ? ' reduce-motion' : ''}`}
      style={{ position: 'absolute', inset: 0 }}
    >
      <Excalidraw
        initialData={initialData}
        excalidrawAPI={handleApi}
        onChange={handleChange}
        generateIdForFile={generateIdForFile}
        // Also called for what is pasted or comes from a library.
        onDuplicate={withoutGeneratedHtml}
        viewModeEnabled={readOnly}
        theme={theme}
        langCode={excalidrawLangCode(language)}
        detectScroll={false}
        handleKeyboardGlobally={false}
        validateEmbeddable={isEmbeddableLink}
        renderEmbeddable={renderEmbeddable}
        UIOptions={{
          canvasActions: {
            export: false,
            loadScene: false,
            saveToActiveFile: false,
            // Excalidraw writes the image itself, past the app's save
            // dialog, and offers no hook to take that over. The note's
            // Export menu saves PNG and SVG the app's way.
            saveAsImage: false,
            toggleTheme: false
          },
          tools: {
            image: true
          }
        }}
      >
        <CanvasMenu
          apiRef={apiRef}
          focusCanvas={focusCanvas}
          keepThenClear={keepThenClear}
        />
      </Excalidraw>
    </div>
  );
}
