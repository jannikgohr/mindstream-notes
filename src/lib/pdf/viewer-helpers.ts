import { PAGE_COLUMN_CLASS, PAGE_FIT_MARGIN } from '$lib/layout/page-layout';
import type {
  PdfAnnotation,
  PdfAnnotationType,
  PdfFormValue,
  PdfRect
} from './types';

export type PdfJs = typeof import('pdfjs-dist');
export type PdfViewer = typeof import('pdfjs-dist/web/pdf_viewer.mjs');
export type PdfDocument = Awaited<ReturnType<PdfJs['getDocument']>['promise']>;
export type PdfPageView = InstanceType<PdfViewer['PDFPageView']>;
export type PdfAnnotationStorage = PdfDocument['annotationStorage'];
export type ZoomMode = 'fixed' | 'fit-width';
export type PdfTool =
  | 'select'
  | 'highlight'
  | 'comment'
  | 'pen'
  | 'signature'
  | 'delete';
export type RenderParams = {
  pageNumber: number;
  version: number;
  zoom: number;
  zoomMode: ZoomMode;
  width: number;
  height: number;
  annotationVersion: number;
  activeTool: PdfTool;
  areaMode: boolean;
  selectedAnnotationId: string | null;
  shouldRender: boolean;
  invalidation: number;
  searchVersion: number;
  isTrashed: boolean;
};
export type PageSize = { width: number; height: number };
export type ZoomAnchor = {
  pageNumber: number;
  xRatio: number;
  yRatio: number;
};
export type PdfViewport = ReturnType<
  Awaited<ReturnType<PdfDocument['getPage']>>['getViewport']
>;
/**
 * Link service for a page's annotation layer. pdf.js already draws each
 * link annotation as an anchor and calls back into this service on click,
 * so it only routes those clicks: external URLs go through the app's
 * scheme policy, in-document destinations go to the viewer.
 */
export function createPdfLinkService(
  pdfViewer: PdfViewer,
  eventBus: InstanceType<PdfViewer['EventBus']>,
  routes: {
    openExternalUrl(url: string): Promise<void> | void;
    followLinkDest(dest: string | unknown[] | null | undefined): Promise<void>;
  }
) {
  const service = new pdfViewer.SimpleLinkService({ eventBus });
  service.addLinkAttributes = (link, url) => {
    link.href = url;
    link.title = url;
    link.rel = 'noopener noreferrer';
    const open = (event: MouseEvent) => {
      if (event.type === 'auxclick' && event.button !== 1) return;
      event.preventDefault();
      void routes.openExternalUrl(url);
    };
    link.addEventListener('click', open);
    link.addEventListener('auxclick', open);
  };
  service.goToDestination = (dest) => routes.followLinkDest(dest);
  return service;
}

export const MIN_ZOOM = 0.5;
export const MAX_ZOOM = 4;
export const ZOOM_STEP = 1.2;
export const QUICK_ZOOMS = [0.5, 0.75, 1, 1.25, 1.5, 2, 3, 4];
export const PDF_PAGE_COLUMN_CLASS = `${PAGE_COLUMN_CLASS} pdf-page-column`;
export const PDF_TO_CSS_UNITS = 96 / 72;
export const MAX_CANVAS_DIM = 16384;
export const MAX_CANVAS_PIXELS = 2 ** 25;
export const SEARCH_DEBOUNCE_MS = 220;
/** Apollo ink, the default for pens and signatures. oklch(0.26 0.026 252) */
const APOLLO_INK = '#1b2530';
export const HIGHLIGHT_COLOR = '#fdd343';
/** Apollo blue. oklch(0.6 0.13 255) */
export const COMMENT_COLOR = '#4682cc';
export const SIGNATURE_COLOR = APOLLO_INK;
export const INK_COLOR = APOLLO_INK;
export const INK_WIDTH = 2.25;
/**
 * Highlighter tints of Apollo's named colours (docs/internal/theming.md), light enough
 * to read text through at highlight opacity, then Apollo ink. Annotations
 * store and export sRGB, so these are hex.
 */
export const ANNOTATION_COLORS = [
  HIGHLIGHT_COLOR, // yellow, oklch(0.88 0.16 92)
  '#fda258', // orange, oklch(0.79 0.14 58)
  '#f5765f', // red, oklch(0.71 0.16 32)
  '#95db6c', // green, oklch(0.82 0.16 135)
  '#6bb9f8', // blue, oklch(0.76 0.12 245)
  '#c98be4', // violet, oklch(0.73 0.14 315)
  APOLLO_INK
];
export const LOCAL_ORIGIN = Symbol('pdf-local-change');
/**
 * Origin tag for a history-version restore. Deliberately distinct from
 * `LOCAL_ORIGIN` so the UndoManager (which tracks only `LOCAL_ORIGIN`) ignores
 * it — a restore is reversed through history, not the per-edit Ctrl+Z stack.
 */
export const HISTORY_RESTORE_ORIGIN = Symbol('pdf-history-restore');
export const RENDER_ROOT_MARGIN = '100% 0%';
export const RENDER_DROP_DELAY_MS = 200;
export const DRAW_KICKOFF_DELAY_MS = 80;

export function pdfAssetIdFromBody(body: string): string | null {
  const trimmed = body.trim();
  if (!trimmed) return null;
  if (trimmed.startsWith('asset_')) return trimmed;
  try {
    const parsed: unknown = JSON.parse(trimmed);
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
      return null;
    }
    const assetId = (parsed as { pdfAssetId?: unknown }).pdfAssetId;
    return typeof assetId === 'string' ? assetId : null;
  } catch {
    return null;
  }
}

export function clampZoom(value: number): number {
  return Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, value));
}

/**
 * The zoom that fits a page this wide (PDF units) to the viewport, as fit
 * width draws each page.
 */
export function fitWidthScale(
  pageWidth: number,
  viewportWidth: number
): number {
  return clampZoom(
    Math.max(280, viewportWidth - PAGE_FIT_MARGIN * 2) / pageWidth
  );
}

/**
 * Whether a page this wide (CSS px, zoom applied) fits the viewport with its
 * margins. The 1px slack absorbs fit-width rounding.
 */
export function pageFitsViewport(
  pageWidth: number,
  viewportWidth: number
): boolean {
  return pageWidth + PAGE_FIT_MARGIN * 2 <= viewportWidth + 1;
}

export function clonePdfFormValue(value: unknown): PdfFormValue | null {
  if (!value || typeof value !== 'object' || Array.isArray(value)) {
    return null;
  }
  try {
    return JSON.parse(JSON.stringify(value)) as PdfFormValue;
  } catch {
    return null;
  }
}

export function buildPdfAnnotation(params: {
  id: string;
  type: PdfAnnotationType;
  pageIndex: number;
  rect: PdfRect | PdfRect[];
  body?: string;
  color: string;
  authorId: string;
  now: string;
  extras?: Partial<Pick<PdfAnnotation, 'strokes' | 'signature'>>;
}): PdfAnnotation {
  const rects = Array.isArray(params.rect) ? params.rect : [params.rect];
  return {
    id: params.id,
    type: params.type,
    pageIndex: params.pageIndex,
    rects,
    color: params.color,
    opacity:
      params.type === 'highlight' ? 0.32 : params.type === 'comment' ? 0.18 : 1,
    authorId: params.authorId,
    createdAt: params.now,
    updatedAt: params.now,
    body: params.body,
    ...params.extras
  };
}

export function isCommentLikeAnnotation(annotation: PdfAnnotation): boolean {
  // A highlight is comment-like once it carries a body string. `undefined`
  // body means a plain highlight, which stays out of the comments sidebar.
  return (
    annotation.type === 'comment' ||
    (annotation.type === 'highlight' && typeof annotation.body === 'string')
  );
}

/**
 * Max pointer travel (px) between pointerdown and pointerup for the
 * gesture to still count as a click on an annotation rather than the
 * start of a text-selection drag.
 */
export const ANNOTATION_CLICK_SLOP_PX = 5;

/**
 * Topmost `.pdf-app-annotation` under a client point. Used by the
 * text-aware tools, where the annotation nodes are pointer-transparent
 * (so drags select the text beneath them) and plain clicks are
 * hit-tested against the rendered rects instead. Later siblings paint
 * on top, so the last match wins.
 */
export function annotationIdAtPoint(
  layer: Element,
  clientX: number,
  clientY: number
): string | null {
  let hit: string | null = null;
  for (const node of layer.querySelectorAll<HTMLElement>(
    '.pdf-app-annotation'
  )) {
    const rect = node.getBoundingClientRect();
    if (
      clientX >= rect.left &&
      clientX <= rect.right &&
      clientY >= rect.top &&
      clientY <= rect.bottom
    ) {
      hit = node.dataset.annotationId ?? hit;
    }
  }
  return hit;
}
