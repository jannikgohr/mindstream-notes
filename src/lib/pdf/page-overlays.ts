/**
 * The two overlays drawn on top of a rendered PDF page.
 *
 * Each is a plain DOM layer rebuilt from scratch whenever its inputs
 * change: search hits, and our annotations (highlights, comments, ink,
 * signatures) together with the pointer handling that creates and edits
 * them.
 *
 * They read the page's current draw state through a [`PageOverlayHost`]
 * rather than closing over it, so the render action can own that state
 * while the overlay code lives here.
 */

import {
  cloneSignatureSnapshot,
  strokeBounds,
  strokeOutlinePath,
  strokePointsAttr
} from '$lib/pdf/stroke-utils';
import type {
  PdfAnnotation,
  PdfAnnotationType,
  PdfRect,
  PdfStrokePoint
} from '$lib/pdf/types';
import {
  ANNOTATION_CLICK_SLOP_PX,
  INK_WIDTH,
  annotationIdAtPoint,
  type PdfViewport,
  type RenderParams
} from '$lib/pdf/viewer-helpers';
import type { PageRenderContext } from './page-render';
import { annotationAriaLabel } from './annotation-labels';
import { annotationCanMove } from './annotation-interaction';
import { pressureWidth } from '$lib/ink/editor-helpers';

/** The per-page draw state the overlays read. Owned by the render action. */
export interface PageOverlayHost {
  readonly pageSurface: HTMLDivElement;
  /** The params of the draw currently on screen. */
  readonly params: RenderParams;
  readonly viewport: PdfViewport | null;
  /** False while the renderer is replacing the page or its coordinate system. */
  readonly gesturesEnabled: boolean;
  /**
   * Teardown for the text-mode click-to-select listeners. They live on
   * the page element, which outlives any single annotation layer, so the
   * host holds the handle rather than the layer.
   */
  textModeClickCleanup: (() => void) | null;
}

export function createPageOverlays(
  ctx: PageRenderContext,
  host: PageOverlayHost
) {
  let activeGesture: (() => void) | null = null;
  let gestureIsCurrent: (() => boolean) | null = null;
  let annotationRefreshPending = false;

  function refreshAfterGesture() {
    if (annotationRefreshPending) {
      annotationRefreshPending = false;
      renderAppAnnotations();
    }
  }

  function cancelGesture() {
    activeGesture?.();
    refreshAfterGesture();
  }

  function canStartGesture(event: PointerEvent) {
    return event.button === 0 && host.gesturesEnabled;
  }

  function beginPointerSession(
    target: EventTarget,
    pointerId: number,
    move: (event: PointerEvent) => void,
    finish: (event: PointerEvent) => void,
    cleanup: () => void
  ) {
    activeGesture?.();
    const viewport = host.viewport;
    const page = host.pageSurface.querySelector('.page');
    const { pageNumber, activeTool, areaMode } = host.params;
    let stopped = false;
    const stop = () => {
      if (stopped) return;
      stopped = true;
      target.removeEventListener('pointermove', onMove);
      target.removeEventListener('pointerup', onUp);
      target.removeEventListener('pointercancel', onCancel);
      if (activeGesture === stop) {
        activeGesture = null;
        gestureIsCurrent = null;
      }
      cleanup();
    };
    const onMove = (event: Event) => {
      const pointer = event as PointerEvent;
      if (pointer.pointerId === pointerId) move(pointer);
    };
    const onUp = (event: Event) => {
      const pointer = event as PointerEvent;
      if (pointer.pointerId !== pointerId) return;
      // Commands may synchronously replace this layer or start another gesture.
      stop();
      try {
        finish(pointer);
      } finally {
        refreshAfterGesture();
      }
    };
    const onCancel = (event: Event) => {
      if ((event as PointerEvent).pointerId === pointerId) cancelGesture();
    };
    activeGesture = stop;
    gestureIsCurrent = () =>
      host.gesturesEnabled &&
      !ctx.isTrashed &&
      host.viewport === viewport &&
      host.pageSurface.querySelector('.page') === page &&
      host.params.pageNumber === pageNumber &&
      host.params.activeTool === activeTool &&
      host.params.areaMode === areaMode;
    target.addEventListener('pointermove', onMove);
    target.addEventListener('pointerup', onUp);
    target.addEventListener('pointercancel', onCancel);
  }

  // Search-hit overlay: translucent boxes over every match on this page,
  // with the active hit emphasised. Read imperatively from the parent's
  // per-page match map; the `searchVersion` param triggers the refresh.
  function renderSearchLayer() {
    const pageEl = host.pageSurface.querySelector<HTMLElement>('.page');
    const viewport = host.viewport;
    if (!pageEl || !viewport) return;
    pageEl.querySelector('.pdf-search-layer')?.remove();
    const matches = ctx.searchMatchesByPage.get(host.params.pageNumber - 1);
    if (!matches || matches.length === 0) return;
    const layer = document.createElement('div');
    layer.className = 'pdf-search-layer';
    for (const match of matches) {
      for (const rect of match.rects) {
        const [x1, y1] = viewport.convertToViewportPoint(rect.x, rect.y);
        const [x2, y2] = viewport.convertToViewportPoint(
          rect.x + rect.width,
          rect.y + rect.height
        );
        const node = document.createElement('div');
        node.className = 'pdf-search-hit';
        if (match.id === ctx.activeSearchMatchId) {
          node.classList.add('pdf-search-hit-active');
        }
        node.dataset.searchMatchId = match.id;
        node.style.left = `${Math.min(x1, x2)}px`;
        node.style.top = `${Math.min(y1, y2)}px`;
        node.style.width = `${Math.abs(x2 - x1)}px`;
        node.style.height = `${Math.abs(y2 - y1)}px`;
        layer.append(node);
      }
    }
    pageEl.append(layer);
  }

  function activateAnnotation(annotation: PdfAnnotation) {
    if (annotation.id.startsWith('shared:')) {
      ctx.selectAnnotation(annotation.id);
      return;
    }
    if (host.params.activeTool === 'delete' && !ctx.isTrashed) {
      ctx.deleteAnnotation(annotation.id);
    } else {
      ctx.selectAnnotation(annotation.id);
    }
  }

  function renderAppAnnotations() {
    // Keep the preview and captured node mounted during annotation-only updates.
    // Apply the latest annotations when the gesture finishes or is cancelled.
    if (activeGesture && gestureIsCurrent?.()) {
      annotationRefreshPending = true;
      return;
    }
    annotationRefreshPending = false;
    cancelGesture();
    const pageEl = host.pageSurface.querySelector<HTMLElement>('.page');
    const viewport = host.viewport;
    if (!pageEl || !viewport) return;

    // Not `disabled`, which pdf.js sets on the read-only fields of the form.
    for (const field of pageEl.querySelectorAll(
      '.annotationLayer :is(input, textarea, select)'
    ))
      field.toggleAttribute('inert', ctx.isTrashed);

    renderSearchLayer();

    pageEl.querySelector('.pdf-app-annotation-layer')?.remove();
    const layer = document.createElement('div');
    layer.className = 'pdf-app-annotation-layer';
    // Text-aware modes (select, plus highlight/comment when NOT in area
    // mode) let pointer events fall through to the text layer so the
    // user can select words; everything else captures drags to draw.
    const textMode =
      host.params.activeTool === 'select' ||
      ((host.params.activeTool === 'highlight' ||
        host.params.activeTool === 'comment') &&
        !host.params.areaMode);
    layer.style.pointerEvents = textMode || ctx.isTrashed ? 'none' : 'auto';
    // In text mode the annotation nodes themselves are also
    // pointer-transparent — otherwise a highlight sitting on top of
    // the text layer would swallow the drag and make its own text
    // unselectable. Clicking an annotation still works: a plain click
    // (no drag, no resulting selection) is hit-tested against the
    // rendered rects below.
    const nodesInterceptPointer = !textMode;
    pageEl.append(layer);

    // Grab-and-drag an ink/signature node. A press that never travels past
    // the click slop just selects; a real drag translates the node live
    // (cheap CSS transform) and commits the PDF-space delta on release.
    function attachMoveHandler(node: HTMLElement, annotation: PdfAnnotation) {
      node.addEventListener('pointerdown', (event) => {
        if (!canStartGesture(event)) return;
        event.preventDefault();
        event.stopPropagation();
        const pageRect = pageEl!.getBoundingClientRect();
        const [pdfStartX, pdfStartY] = viewport!.convertToPdfPoint(
          event.clientX - pageRect.left,
          event.clientY - pageRect.top
        );
        const startClientX = event.clientX;
        const startClientY = event.clientY;
        let moving = false;

        const onMove = (moveEvent: PointerEvent) => {
          const dxPx = moveEvent.clientX - startClientX;
          const dyPx = moveEvent.clientY - startClientY;
          if (!moving && Math.hypot(dxPx, dyPx) <= ANNOTATION_CLICK_SLOP_PX) {
            return;
          }
          moving = true;
          node.classList.add('pdf-app-annotation-moving');
          node.style.transform = `translate(${dxPx}px, ${dyPx}px)`;
        };
        const onUp = (upEvent: PointerEvent) => {
          if (!moving) {
            ctx.selectAnnotation(annotation.id);
            return;
          }
          const [pdfEndX, pdfEndY] = viewport!.convertToPdfPoint(
            upEvent.clientX - pageRect.left,
            upEvent.clientY - pageRect.top
          );
          ctx.moveAnnotation(
            annotation.id,
            pdfEndX - pdfStartX,
            pdfEndY - pdfStartY
          );
        };
        beginPointerSession(node, event.pointerId, onMove, onUp, () => {
          if (node.hasPointerCapture?.(event.pointerId)) {
            node.releasePointerCapture(event.pointerId);
          }
          node.classList.remove('pdf-app-annotation-moving');
          node.style.transform = '';
        });
        node.setPointerCapture?.(event.pointerId);
      });
    }

    const pageAnnotations = ctx.annotations.filter(
      (annotation) => annotation.pageIndex === host.params.pageNumber - 1
    );
    for (const annotation of pageAnnotations) {
      const rectCount = annotation.rects.length;
      const selected = annotation.id === host.params.selectedAnnotationId;
      const bounds = { left: Infinity, top: Infinity, right: 0, bottom: 0 };
      for (const [rectIndex, rect] of annotation.rects.entries()) {
        const [x1, y1] = viewport.convertToViewportPoint(rect.x, rect.y);
        const [x2, y2] = viewport.convertToViewportPoint(
          rect.x + rect.width,
          rect.y + rect.height
        );
        const left = Math.min(x1, x2);
        const top = Math.min(y1, y2);
        const width = Math.abs(x2 - x1);
        const height = Math.abs(y2 - y1);
        bounds.left = Math.min(bounds.left, left);
        bounds.top = Math.min(bounds.top, top);
        bounds.right = Math.max(bounds.right, left + width);
        bounds.bottom = Math.max(bounds.bottom, top + height);
        const node = document.createElement('div');
        node.className = `pdf-app-annotation pdf-app-annotation-${annotation.type}`;
        if (selected) {
          node.classList.add(
            rectCount === 1
              ? 'pdf-app-annotation-selected'
              : 'pdf-app-annotation-framed'
          );
        }
        if (annotation.resolved) {
          node.classList.add('pdf-app-annotation-resolved');
        }
        node.dataset.annotationId = annotation.id;
        node.tabIndex = 0;
        node.setAttribute('role', 'button');
        node.setAttribute(
          'aria-label',
          annotationAriaLabel(
            annotation,
            rectIndex,
            rectCount,
            host.params.selectedAnnotationId,
            host.params.activeTool
          )
        );
        node.setAttribute(
          'aria-pressed',
          annotation.id === host.params.selectedAnnotationId ? 'true' : 'false'
        );
        node.style.left = `${left}px`;
        node.style.top = `${top}px`;
        node.style.width = `${width}px`;
        node.style.height = `${height}px`;
        node.style.setProperty('--annotation-color', annotation.color);
        node.style.setProperty('--annotation-opacity', `${annotation.opacity}`);
        if (!nodesInterceptPointer) node.style.pointerEvents = 'none';
        node.title = annotation.body || node.getAttribute('aria-label') || '';
        if (annotation.type === 'signature' && annotation.signature) {
          const svg = document.createElementNS(
            'http://www.w3.org/2000/svg',
            'svg'
          );
          svg.setAttribute(
            'viewBox',
            `0 0 ${annotation.signature.width} ${annotation.signature.height}`
          );
          svg.setAttribute('preserveAspectRatio', 'xMidYMid meet');
          svg.classList.add('pdf-app-stroke-svg');
          if (annotation.signature.image?.dataUrl) {
            const image = document.createElementNS(
              'http://www.w3.org/2000/svg',
              'image'
            );
            image.setAttribute('href', annotation.signature.image.dataUrl);
            image.setAttribute('x', '0');
            image.setAttribute('y', '0');
            image.setAttribute('width', `${annotation.signature.width}`);
            image.setAttribute('height', `${annotation.signature.height}`);
            image.setAttribute('preserveAspectRatio', 'xMidYMid meet');
            svg.append(image);
          } else {
            for (const stroke of annotation.signature.strokes) {
              // Filled outline path (variable width via point pressure)
              // — same rendering as SignatureStrokes.svelte.
              const path = document.createElementNS(
                'http://www.w3.org/2000/svg',
                'path'
              );
              path.setAttribute('d', strokeOutlinePath(stroke));
              path.setAttribute('fill', stroke.color);
              path.setAttribute('stroke', 'none');
              svg.append(path);
            }
          }
          node.append(svg);
        } else if (annotation.type === 'ink' && annotation.strokes) {
          const svg = document.createElementNS(
            'http://www.w3.org/2000/svg',
            'svg'
          );
          svg.setAttribute('viewBox', `0 0 ${width} ${height}`);
          svg.classList.add('pdf-app-stroke-svg');
          for (const stroke of annotation.strokes) {
            if (annotation.id.startsWith('shared:')) {
              for (let i = 1; i < stroke.points.length; i++) {
                const first = stroke.points[i - 1],
                  last = stroke.points[i];
                const line = document.createElementNS(
                  'http://www.w3.org/2000/svg',
                  'polyline'
                );
                line.setAttribute(
                  'points',
                  [first, last]
                    .map((point) => {
                      const [x, y] = viewport.convertToViewportPoint(
                        point.x,
                        point.y
                      );
                      return `${x - left},${y - top}`;
                    })
                    .join(' ')
                );
                line.setAttribute('fill', 'none');
                line.setAttribute('stroke', stroke.color);
                line.setAttribute(
                  'stroke-width',
                  `${stroke.width * viewport.scale * pressureWidth(((first.pressure ?? 1) + (last.pressure ?? 1)) / 2)}`
                );
                line.setAttribute('stroke-linecap', 'round');
                svg.append(line);
              }
              continue;
            }
            const polyline = document.createElementNS(
              'http://www.w3.org/2000/svg',
              'polyline'
            );
            const points = stroke.points
              .map((point) => {
                const [pointX, pointY] = viewport.convertToViewportPoint(
                  point.x,
                  point.y
                );
                return `${pointX - left},${pointY - top}`;
              })
              .join(' ');
            polyline.setAttribute('points', points);
            polyline.setAttribute('fill', 'none');
            polyline.setAttribute('stroke', stroke.color);
            polyline.setAttribute(
              'stroke-width',
              `${stroke.width * viewport.scale}`
            );
            polyline.setAttribute('stroke-linecap', 'round');
            polyline.setAttribute('stroke-linejoin', 'round');
            svg.append(polyline);
          }
          node.append(svg);
        }
        // Ink and signatures float above the page, so in select mode the
        // user can grab and drag them to reposition. Highlights/comments
        // stay anchored to the text they mark and are not movable.
        const movable =
          !ctx.isTrashed &&
          !annotation.id.startsWith('shared:') &&
          annotationCanMove(annotation.type, host.params.activeTool, textMode);
        if (movable) {
          node.style.pointerEvents = 'auto';
          node.classList.add('pdf-app-annotation-movable');
          attachMoveHandler(node, annotation);
        } else {
          node.addEventListener('pointerdown', (event) => {
            event.preventDefault();
            event.stopPropagation();
            activateAnnotation(annotation);
          });
        }
        node.addEventListener('keydown', (event) => {
          if (event.key !== 'Enter' && event.key !== ' ') return;
          event.preventDefault();
          event.stopPropagation();
          activateAnnotation(annotation);
        });
        layer.append(node);
      }
      // One frame around every line of a multi-line selection; an outline per
      // rect would cross into the lines above and below.
      if (selected && rectCount > 1) {
        const frame = document.createElement('div');
        frame.className = 'pdf-app-annotation-selection';
        frame.setAttribute('aria-hidden', 'true');
        frame.style.left = `${bounds.left}px`;
        frame.style.top = `${bounds.top}px`;
        frame.style.width = `${bounds.right - bounds.left}px`;
        frame.style.height = `${bounds.bottom - bounds.top}px`;
        layer.append(frame);
      }
    }

    // Click-to-select for text mode: with the annotation nodes
    // pointer-transparent, discriminate click from drag on the page
    // itself. A press that travels less than the slop and leaves no
    // text selection behind selects the annotation under the pointer;
    // anything else is a selection drag and stays untouched.
    host.textModeClickCleanup?.();
    host.textModeClickCleanup = null;
    if (textMode && !ctx.isTrashed) {
      const controller = new AbortController();
      let downPoint: { x: number; y: number } | null = null;
      pageEl.addEventListener(
        'pointerdown',
        (event) => {
          downPoint =
            event.button === 0 ? { x: event.clientX, y: event.clientY } : null;
        },
        { signal: controller.signal }
      );
      pageEl.addEventListener(
        'pointerup',
        (event) => {
          const start = downPoint;
          downPoint = null;
          if (!start) return;
          const travel = Math.hypot(
            event.clientX - start.x,
            event.clientY - start.y
          );
          if (travel > ANNOTATION_CLICK_SLOP_PX) return;
          const selection = window.getSelection();
          if (selection && !selection.isCollapsed) return;
          const id = annotationIdAtPoint(layer, event.clientX, event.clientY);
          if (id) ctx.selectAnnotation(id);
        },
        { signal: controller.signal }
      );
      host.textModeClickCleanup = () => controller.abort();
    }

    if (host.params.activeTool === 'pen') {
      layer.addEventListener('pointerdown', (event) => {
        if (!canStartGesture(event)) return;
        event.preventDefault();
        const pageRect = pageEl.getBoundingClientRect();
        const preview = document.createElementNS(
          'http://www.w3.org/2000/svg',
          'svg'
        );
        preview.setAttribute(
          'viewBox',
          `0 0 ${pageRect.width} ${pageRect.height}`
        );
        preview.classList.add('pdf-app-ink-preview');
        const previewStroke = document.createElementNS(
          'http://www.w3.org/2000/svg',
          'polyline'
        );
        previewStroke.setAttribute('fill', 'none');
        previewStroke.setAttribute('stroke', ctx.inkColor);
        previewStroke.setAttribute(
          'stroke-width',
          `${INK_WIDTH * viewport.scale}`
        );
        previewStroke.setAttribute('stroke-linecap', 'round');
        previewStroke.setAttribute('stroke-linejoin', 'round');
        preview.append(previewStroke);
        layer.append(preview);

        const pdfPoints: PdfStrokePoint[] = [];
        const viewportPoints: PdfStrokePoint[] = [];
        const pushPoint = (clientX: number, clientY: number) => {
          const x = clientX - pageRect.left;
          const y = clientY - pageRect.top;
          const previous = viewportPoints[viewportPoints.length - 1];
          if (previous && Math.hypot(x - previous.x, y - previous.y) < 1.5) {
            return;
          }
          const [pdfX, pdfY] = viewport.convertToPdfPoint(x, y);
          pdfPoints.push({ x: pdfX, y: pdfY });
          viewportPoints.push({ x, y });
          previewStroke.setAttribute(
            'points',
            strokePointsAttr(viewportPoints)
          );
        };

        pushPoint(event.clientX, event.clientY);

        const onMove = (moveEvent: PointerEvent) => {
          pushPoint(moveEvent.clientX, moveEvent.clientY);
        };
        const onUp = (upEvent: PointerEvent) => {
          pushPoint(upEvent.clientX, upEvent.clientY);
          if (pdfPoints.length < 2) return;
          const rect = strokeBounds(pdfPoints, INK_WIDTH * 2);
          if (rect.width < 1 || rect.height < 1) return;
          ctx.createAnnotation(
            'ink',
            host.params.pageNumber - 1,
            rect,
            undefined,
            {
              strokes: [
                {
                  id: crypto.randomUUID(),
                  points: pdfPoints,
                  color: ctx.inkColor,
                  width: INK_WIDTH
                }
              ]
            }
          );
        };

        beginPointerSession(window, event.pointerId, onMove, onUp, () =>
          preview.remove()
        );
      });
      return;
    }

    // Drag-to-draw a rectangle is for signatures and for highlight/comment
    // only in area mode. In text mode highlight/comment come from the
    // selection (see the selection effect), so no drag handler here.
    const wantsAreaDraw =
      host.params.activeTool === 'signature' ||
      ((host.params.activeTool === 'highlight' ||
        host.params.activeTool === 'comment') &&
        host.params.areaMode);
    if (!wantsAreaDraw) {
      return;
    }

    layer.addEventListener('pointerdown', (event) => {
      if (!canStartGesture(event)) return;
      event.preventDefault();
      if (
        host.params.activeTool === 'signature' &&
        ctx.savedSignatures.length === 0
      ) {
        ctx.openSignaturePad();
        ctx.resetToolToSelect();
        return;
      }
      const pageRect = pageEl.getBoundingClientRect();
      const startX = event.clientX - pageRect.left;
      const startY = event.clientY - pageRect.top;
      const [pdfStartX, pdfStartY] = viewport.convertToPdfPoint(startX, startY);
      const preview = document.createElement('div');
      preview.className = `pdf-app-annotation pdf-app-annotation-preview pdf-app-annotation-${host.params.activeTool}`;
      layer.append(preview);

      const updatePreview = (clientX: number, clientY: number) => {
        const x = clientX - pageRect.left;
        const y = clientY - pageRect.top;
        preview.style.left = `${Math.min(startX, x)}px`;
        preview.style.top = `${Math.min(startY, y)}px`;
        preview.style.width = `${Math.abs(x - startX)}px`;
        preview.style.height = `${Math.abs(y - startY)}px`;
      };

      const onMove = (moveEvent: PointerEvent) => {
        updatePreview(moveEvent.clientX, moveEvent.clientY);
      };
      const onUp = (upEvent: PointerEvent) => {
        const endX = upEvent.clientX - pageRect.left;
        const endY = upEvent.clientY - pageRect.top;
        const [pdfEndX, pdfEndY] = viewport.convertToPdfPoint(endX, endY);
        let rect: PdfRect = {
          x: Math.min(pdfStartX, pdfEndX),
          y: Math.min(pdfStartY, pdfEndY),
          width: Math.abs(pdfEndX - pdfStartX),
          height: Math.abs(pdfEndY - pdfStartY)
        };

        if (
          host.params.activeTool === 'comment' &&
          (rect.width < 4 || rect.height < 4)
        ) {
          rect = {
            x: pdfStartX,
            y: pdfStartY - 36,
            width: 96,
            height: 36
          };
        }
        if (
          host.params.activeTool === 'signature' &&
          (rect.width < 4 || rect.height < 4)
        ) {
          rect = {
            x: pdfStartX,
            y: pdfStartY - 48,
            width: 180,
            height: 48
          };
        }
        if (rect.width < 4 || rect.height < 4) return;

        const annotationType: PdfAnnotationType =
          host.params.activeTool === 'comment'
            ? 'comment'
            : host.params.activeTool === 'signature'
              ? 'signature'
              : 'highlight';
        const activeSignature =
          annotationType === 'signature' ? ctx.getActiveSignature() : null;
        const signature =
          annotationType === 'signature' && activeSignature
            ? cloneSignatureSnapshot(activeSignature)
            : undefined;
        if (annotationType === 'signature' && !signature) return;
        // Comments are created empty; the sidebar editor opens focused
        // for the body (see commentDraftFocusId), replacing window.prompt.
        ctx.createAnnotation(
          annotationType,
          host.params.pageNumber - 1,
          rect,
          undefined,
          signature ? { signature } : {}
        );
      };

      beginPointerSession(window, event.pointerId, onMove, onUp, () =>
        preview.remove()
      );
    });
  }

  return { renderAppAnnotations, renderSearchLayer, cancelGesture };
}
