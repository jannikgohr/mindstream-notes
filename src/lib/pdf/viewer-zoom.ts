/**
 * Zoom and horizontal panning for the PDF viewer.
 *
 * Two things live here because they are inseparable: choosing a zoom
 * level (fixed steps, fit-width, pinch, ctrl+wheel) and keeping the right
 * part of the page under the user's eye afterwards. Zooming around a
 * point means converting that point to a page-relative anchor before the
 * layout changes and scrolling back to it after — so the anchor maths and
 * the scroll maths cannot sensibly be separated. The same anchor holds the
 * view when a page's real size replaces the guess, or when the pane resizes.
 *
 * The gesture bookkeeping is private to the controller; only the values
 * the viewer renders (zoom, mode, menu state) live in the component and
 * are reached through [`ViewerZoomContext`].
 */

import { tick } from 'svelte';
import {
  PAGE_FIT_MARGIN,
  PAGE_SCROLL_PADDING_Y
} from '$lib/layout/page-layout';
import {
  clampZoom,
  pageFitsViewport,
  type ZoomAnchor,
  type ZoomMode
} from '$lib/pdf/viewer-helpers';

export interface ViewerZoomContext {
  readonly container: HTMLDivElement | null;
  /** The page the viewer currently considers active. */
  readonly activePageNumber: number;
  /** The zoom actually in effect, i.e. fit-width resolved to a number. */
  readonly effectiveZoom: number;
  zoom: number;
  zoomMode: ZoomMode;
  zoomMenuOpen: boolean;
}

/** A point of a page and where in the scroller it stays. */
type Hold = {
  at: 'page-top' | 'middle' | 'pointer';
  anchor: ZoomAnchor;
  /** Null leaves the horizontal position alone. */
  x: number | null;
  y: number;
};

/** A hold and the size of the pane it was made in. */
type Kept = Hold & { width: number; height: number };

/** Where a reader is in a PDF, for a viewer that is built anew. */
export type PdfPlace = Kept & { zoom: number; zoomMode: ZoomMode };

/** How long after a scroll event the reader still counts as scrolling. */
const SCROLL_REST_MS = 200;

export function createViewerZoom(ctx: ViewerZoomContext) {
  // Pinch-zoom gesture bookkeeping, and the token that lets a newer zoom
  // supersede an in-flight anchored scroll. All of it is private to this
  // controller.
  const touchZoomPointers = new Map<
    number,
    { clientX: number; clientY: number }
  >();
  let touchZoomAnchor: ZoomAnchor | null = null;
  let touchZoomDistance: number | null = null;
  let touchZoomStartZoom = 1;
  let touchZoomActive = false;
  let zoomScrollToken = 0;
  let horizontalCenterFrame = 0;
  let initialHorizontalCenterDone = false;
  // The page whose row gained its gutter, until a centring frame applies it.
  // A later pass can replace the frame before it runs.
  let gutterGainedOn: number | null = null;
  // The last hold and where the scroller came to rest for it. It counts until
  // something else scrolls: a hold that was clamped at an end of the document
  // still has its point to reach when the pages change size again.
  let held: (Hold & { top: number; left: number }) | null = null;
  // Where the reader was last. Taking a hidden tab's pane out of the page
  // resets its scroll without an event, so the place is known by then.
  let kept: Kept | null = null;
  let hidden = false;
  let scrolling = false;
  let scrollRestTimer: ReturnType<typeof setTimeout> | undefined;
  let scrollRestFrame = 0;

  function setFixedZoom(value: number) {
    const hold = holdAtMiddle();
    ctx.zoomMenuOpen = false;
    void zoomHolding(() => {
      ctx.zoomMode = 'fixed';
      ctx.zoom = clampZoom(value);
    }, hold);
  }

  function setFitWidthZoom() {
    const hold = holdAtMiddle();
    ctx.zoomMenuOpen = false;
    void zoomHolding(
      () => {
        ctx.zoomMode = 'fit-width';
      },
      hold && { ...hold, x: null }
    );
    scheduleHorizontalCenter();
  }

  function zoomBy(factor: number) {
    setFixedZoom(ctx.effectiveZoom * factor);
  }

  function toggleZoomMenu() {
    ctx.zoomMenuOpen = !ctx.zoomMenuOpen;
  }

  function pageHostForFigure(figure: HTMLElement): HTMLElement | null {
    return figure.querySelector<HTMLElement>('.pdf-page-host');
  }

  function figureForPage(pageNumber: number): HTMLElement | null {
    return (
      ctx.container?.querySelector<HTMLElement>(
        `figure[data-page-number="${pageNumber}"]`
      ) ?? null
    );
  }

  /** The nearest scroll position the scroller can take. */
  function reachable(left: number, top: number) {
    const el = ctx.container!;
    const clamp = (value: number, max: number) =>
      Math.min(Math.max(0, max), Math.max(0, value));
    return {
      left: clamp(left, el.scrollWidth - el.clientWidth),
      top: clamp(top, el.scrollHeight - el.clientHeight)
    };
  }

  function clampScrollerPosition() {
    if (!ctx.container) return;
    const { scrollLeft, scrollTop } = ctx.container;
    const { left, top } = reachable(scrollLeft, scrollTop);
    // Only write when actually out of range. Assigning scrollLeft/scrollTop —
    // even to their current value — aborts any in-flight smooth scroll (e.g.
    // the one started by scrollToPage), which is what broke page navigation.
    if (left !== scrollLeft) ctx.container.scrollLeft = left;
    if (top !== scrollTop) ctx.container.scrollTop = top;
  }

  function offsetInsideScroller(el: HTMLElement): {
    left: number;
    top: number;
  } {
    if (!ctx.container) return { left: 0, top: 0 };
    const scrollerRect = ctx.container.getBoundingClientRect();
    const rect = el.getBoundingClientRect();
    return {
      left: rect.left - scrollerRect.left + ctx.container.scrollLeft,
      top: rect.top - scrollerRect.top + ctx.container.scrollTop
    };
  }

  function pageFitsViewportWidth(pageHost: HTMLElement): boolean {
    if (!ctx.container) return false;
    // The layout decides with fractional widths; offsetWidth rounds.
    return pageFitsViewport(
      pageHost.getBoundingClientRect().width,
      ctx.container.clientWidth
    );
  }

  // Where every page wider than the viewport shows its left edge at the
  // margin: each sits behind half a viewport of panning gutter. A page that
  // fits stays centred at any scroll position (its row sticks to the
  // viewport), so centring it means moving here, which lines the wide pages
  // of the same PDF up with it.
  function restingScrollLeft(): number {
    if (!ctx.container) return 0;
    return ctx.container.clientWidth / 2 - PAGE_FIT_MARGIN;
  }

  // The scrollLeft that horizontally centers a page (or left-aligns it with a
  // small margin when it's wider than the viewport), clamped to range. Returns
  // null when the page isn't laid out yet.
  function targetScrollLeftForPage(pageNumber: number): number | null {
    if (!ctx.container) return null;
    const figure = figureForPage(pageNumber);
    const pageHost = figure ? pageHostForFigure(figure) : null;
    if (!pageHost) return null;
    const desired = pageFitsViewportWidth(pageHost)
      ? restingScrollLeft()
      : offsetInsideScroller(pageHost).left - PAGE_FIT_MARGIN;
    return reachable(desired, 0).left;
  }

  function centerPageHorizontally(pageNumber = ctx.activePageNumber): boolean {
    if (!ctx.container) return false;
    const left = targetScrollLeftForPage(pageNumber);
    if (left == null) return false;
    // Even an unchanged value aborts an in-flight smooth scroll.
    if (left !== ctx.container.scrollLeft) ctx.container.scrollLeft = left;
    return true;
  }

  function scheduleHorizontalCenter(pageNumber = ctx.activePageNumber) {
    cancelAnimationFrame(horizontalCenterFrame);
    horizontalCenterFrame = requestAnimationFrame(() => {
      centerPageHorizontally(pageNumber);
    });
  }

  /** The page under a height of the window, or the nearest one. */
  function pageHostAtClientY(clientY: number): HTMLElement | null {
    const hosts =
      ctx.container?.querySelectorAll<HTMLElement>(
        'figure[data-page-number] .pdf-page-host'
      ) ?? [];
    if (!hosts.length) return null;
    // This runs on every scroll, and a PDF can have thousands of pages.
    let first = 0;
    let last = hosts.length - 1;
    while (first < last) {
      const mid = (first + last) >> 1;
      if (hosts[mid].getBoundingClientRect().bottom < clientY) first = mid + 1;
      else last = mid;
    }
    if (first === 0) return hosts[0];
    const above = clientY - hosts[first - 1].getBoundingClientRect().bottom;
    const below = hosts[first].getBoundingClientRect().top - clientY;
    return above <= below ? hosts[first - 1] : hosts[first];
  }

  function zoomAnchorAtClientPoint(
    clientX: number,
    clientY: number
  ): ZoomAnchor | null {
    const pageHost = pageHostAtClientY(clientY);
    const pageNumber = Number(
      pageHost?.closest<HTMLElement>('figure')?.dataset.pageNumber
    );
    if (!pageHost || !Number.isFinite(pageNumber)) return null;
    const rect = pageHost.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return null;
    return {
      pageNumber,
      xRatio: Math.min(1, Math.max(0, (clientX - rect.left) / rect.width)),
      yRatio: Math.min(1, Math.max(0, (clientY - rect.top) / rect.height))
    };
  }

  function currentHold(): Hold | null {
    if (!held || held.top !== ctx.container?.scrollTop) return null;
    return held.left === ctx.container.scrollLeft ? held : { ...held, x: null };
  }

  function holdAtMiddle(): Hold | null {
    if (!ctx.container) return null;
    const x = ctx.container.clientWidth / 2;
    const y = ctx.container.clientHeight / 2;
    const current = currentHold();
    if (current?.at === 'middle' && current.x !== null) return current;
    const rect = ctx.container.getBoundingClientRect();
    const anchor = zoomAnchorAtClientPoint(rect.left + x, rect.top + y);
    const host = anchor && pageHostAtClientY(rect.top + y);
    if (!host) return null;
    // Between two pages the anchor is the nearest edge, not the middle itself.
    const page = host.getBoundingClientRect();
    return {
      at: 'middle',
      anchor,
      x: page.left - rect.left + anchor.xRatio * page.width,
      y: page.top - rect.top + anchor.yRatio * page.height
    };
  }

  /** Scroll at once so the held point is where the hold wants it. */
  function place(hold: Hold) {
    const figure = figureForPage(hold.anchor.pageNumber);
    const pageHost = figure ? pageHostForFigure(figure) : null;
    if (!ctx.container?.clientWidth || !pageHost) return;
    const { scrollLeft, scrollTop } = ctx.container;
    const pageOffset = offsetInsideScroller(pageHost);
    const { anchor, x, y } = hold;
    let left = scrollLeft;
    if (x !== null)
      left = pageFitsViewportWidth(pageHost)
        ? restingScrollLeft()
        : pageOffset.left + anchor.xRatio * pageHost.offsetWidth - x;
    const target = reachable(
      left,
      pageOffset.top + anchor.yRatio * pageHost.offsetHeight - y
    );
    // Writing even an equal position ends a smooth scroll that is under way.
    if (Math.abs(target.top - scrollTop) >= 1)
      ctx.container.scrollTop = target.top;
    if (Math.abs(target.left - scrollLeft) >= 1)
      ctx.container.scrollLeft = target.left;
    held = {
      ...hold,
      top: ctx.container.scrollTop,
      left: ctx.container.scrollLeft
    };
    hidden = false;
    keep();
  }

  function keep() {
    if (hidden || !ctx.container?.clientWidth) return;
    const { clientWidth: width, clientHeight: height } = ctx.container;
    const hold = currentHold();
    const atPageTop = hold?.at === 'page-top' && hold.x !== null;
    const place = atPageTop ? hold : holdAtMiddle();
    if (place) kept = { ...place, width, height };
  }

  /** The kept place, with the middle still in the middle of a pane that has
   *  another size by now. */
  function keptHold(): Hold | null {
    if (!kept || kept.at === 'page-top' || !ctx.container) return kept;
    const { x, y, width, height } = kept;
    return {
      ...kept,
      x: x && x + (ctx.container.clientWidth - width) / 2,
      y: y + (ctx.container.clientHeight - height) / 2
    };
  }

  /** The pane went out of the page. The next `holdWhile` that finds it back
   *  returns to where the reader was. */
  function hide() {
    hidden = true;
  }

  /** Where the reader is, for a viewer that takes over from this one. */
  function savedPlace(): PdfPlace | null {
    if (!kept) return null;
    return { ...kept, zoom: ctx.zoom, zoomMode: ctx.zoomMode };
  }

  /** Go to a saved place as soon as the pane has its size. */
  function openAt({ zoom, zoomMode, ...place }: PdfPlace) {
    ctx.zoom = zoom;
    ctx.zoomMode = zoomMode;
    kept = place;
    hidden = true;
    initialHorizontalCenterDone = true;
  }

  /** Go to the top of a page at once and stay there while sizes arrive. */
  function jumpToPage(pageNumber: number) {
    place({
      at: 'page-top',
      anchor: { pageNumber, xRatio: 0, yRatio: 0 },
      x: PAGE_FIT_MARGIN,
      y: PAGE_SCROLL_PADDING_Y
    });
  }

  /** Hold the middle after a scroll that was not the reader's. */
  function holdHere() {
    const middle = holdAtMiddle();
    if (!middle || !ctx.container) return;
    const { scrollTop: top, scrollLeft: left } = ctx.container;
    held = { ...middle, x: null, top, left };
  }

  /** Forget the last jump, so a later one to the same position replaces it. */
  function letGo() {
    held = null;
    // A zoom places the view again in the next frame, over a jump made since.
    zoomScrollToken += 1;
  }

  /** The page of the last jump, while the view still rests on it. */
  function jumpedToPage(): number | null {
    const hold = currentHold();
    return hold?.at === 'page-top' ? hold.anchor.pageNumber : null;
  }

  /** Make a change that moves pages, and keep the view where it was. */
  async function holdWhile(change: () => void) {
    if (!ctx.container?.clientWidth) return change();
    let hold = hidden ? keptHold() : currentHold();
    if (!hold) {
      const middle = holdAtMiddle();
      hold = middle && { ...middle, x: null };
    }
    hidden = false;
    change();
    await tick();
    if (hold) place(hold);
  }

  function noteScroll() {
    keep();
    if (currentHold()) return;
    scrolling = true;
    clearTimeout(scrollRestTimer);
    cancelAnimationFrame(scrollRestFrame);
    // Drawing a page can hold up scroll events for longer than the wait. They
    // come before the next frame, and start the wait again.
    scrollRestTimer = setTimeout(() => {
      scrollRestFrame = requestAnimationFrame(() => (scrolling = false));
    }, SCROLL_REST_MS);
  }

  /**
   * Apply a page's real size. WebKit ends a wheel scroll or a fling when
   * scrollTop is written, so a view on the move is left to move. No scroll
   * event tells of that.
   */
  async function applyPageSize(change: () => void) {
    if (!scrolling || currentHold()) return holdWhile(change);
    change();
    await tick();
    keep();
  }

  async function zoomHolding(change: () => void, hold: Hold | null) {
    const token = ++zoomScrollToken;
    change();
    await tick();
    if (token !== zoomScrollToken || !hold) return;
    place(hold);
    // The centring pass of this change runs in the next frame. A page zoomed
    // past the viewport would lose its horizontal place to it.
    requestAnimationFrame(() => {
      if (token === zoomScrollToken) place(hold);
    });
  }

  async function zoomToAnchor(
    nextZoom: number,
    anchor: ZoomAnchor | null,
    clientX: number,
    clientY: number
  ) {
    if (!ctx.container) return;
    const next = clampZoom(nextZoom);
    if (Math.abs(next - ctx.effectiveZoom) < 0.001) return;
    const rect = ctx.container.getBoundingClientRect();
    await zoomHolding(
      () => {
        ctx.zoomMode = 'fixed';
        ctx.zoom = next;
      },
      anchor && {
        at: 'pointer',
        anchor,
        x: clientX - rect.left,
        y: clientY - rect.top
      }
    );
  }

  async function zoomAroundClientPoint(
    nextZoom: number,
    clientX: number,
    clientY: number
  ) {
    await zoomToAnchor(
      nextZoom,
      zoomAnchorAtClientPoint(clientX, clientY),
      clientX,
      clientY
    );
  }

  async function zoomFromWheel(
    deltaY: number,
    clientX: number,
    clientY: number
  ) {
    await zoomAroundClientPoint(
      ctx.effectiveZoom * Math.exp(-deltaY * 0.001),
      clientX,
      clientY
    );
  }

  function touchDistance(): number | null {
    if (touchZoomPointers.size < 2) return null;
    const points = Array.from(touchZoomPointers.values()).slice(0, 2);
    return Math.hypot(
      points[0].clientX - points[1].clientX,
      points[0].clientY - points[1].clientY
    );
  }

  function touchCenter(): { clientX: number; clientY: number } | null {
    if (touchZoomPointers.size < 2) return null;
    const points = Array.from(touchZoomPointers.values()).slice(0, 2);
    return {
      clientX: (points[0].clientX + points[1].clientX) * 0.5,
      clientY: (points[0].clientY + points[1].clientY) * 0.5
    };
  }

  function touchPinchZoom(node: HTMLElement) {
    const captureOptions = { capture: true };
    const moveOptions = { capture: true, passive: false };
    const clearPointer = (id: number) => {
      touchZoomPointers.delete(id);
      if (touchZoomPointers.size < 2) {
        touchZoomAnchor = null;
        touchZoomDistance = null;
        touchZoomStartZoom = ctx.effectiveZoom;
        touchZoomActive = false;
      }
    };

    const onPointerDown = (event: PointerEvent) => {
      if (event.pointerType !== 'touch') return;
      touchZoomPointers.set(event.pointerId, {
        clientX: event.clientX,
        clientY: event.clientY
      });
      if (touchZoomPointers.size === 2) {
        const center = touchCenter();
        touchZoomDistance = touchDistance();
        touchZoomAnchor = center
          ? zoomAnchorAtClientPoint(center.clientX, center.clientY)
          : null;
        touchZoomStartZoom = ctx.effectiveZoom;
        touchZoomActive = true;
      }
    };

    const onPointerMove = (event: PointerEvent) => {
      if (event.pointerType !== 'touch') return;
      if (!touchZoomPointers.has(event.pointerId)) return;
      touchZoomPointers.set(event.pointerId, {
        clientX: event.clientX,
        clientY: event.clientY
      });
      if (!touchZoomActive || touchZoomPointers.size < 2) return;
      const nextDistance = touchDistance();
      const center = touchCenter();
      if (!nextDistance || !touchZoomDistance || !center) return;
      event.preventDefault();
      const factor = nextDistance / touchZoomDistance;
      void zoomToAnchor(
        touchZoomStartZoom * factor,
        touchZoomAnchor,
        center.clientX,
        center.clientY
      );
    };

    const onPointerEnd = (event: PointerEvent) => {
      if (event.pointerType !== 'touch') return;
      clearPointer(event.pointerId);
    };

    node.addEventListener('pointerdown', onPointerDown, captureOptions);
    node.addEventListener('pointermove', onPointerMove, moveOptions);
    node.addEventListener('pointerup', onPointerEnd, captureOptions);
    node.addEventListener('pointercancel', onPointerEnd, captureOptions);
    node.addEventListener('lostpointercapture', onPointerEnd, captureOptions);
    return {
      destroy() {
        node.removeEventListener('pointerdown', onPointerDown, captureOptions);
        node.removeEventListener('pointermove', onPointerMove, moveOptions);
        node.removeEventListener('pointerup', onPointerEnd, captureOptions);
        node.removeEventListener('pointercancel', onPointerEnd, captureOptions);
        node.removeEventListener(
          'lostpointercapture',
          onPointerEnd,
          captureOptions
        );
        touchZoomPointers.clear();
        touchZoomAnchor = null;
        touchZoomDistance = null;
        touchZoomStartZoom = ctx.effectiveZoom;
        touchZoomActive = false;
      }
    };
  }

  function ctrlWheelZoom(node: HTMLElement) {
    const onWheel = (e: WheelEvent) => {
      if (e.ctrlKey) {
        e.preventDefault();
        void zoomFromWheel(e.deltaY, e.clientX, e.clientY);
        return;
      }
      if (e.shiftKey) {
        e.preventDefault();
        node.scrollLeft += e.deltaY + e.deltaX;
        clampScrollerPosition();
        return;
      }
      if (Math.abs(e.deltaX) > 0) {
        e.preventDefault();
        node.scrollLeft += e.deltaX;
        node.scrollTop += e.deltaY;
        clampScrollerPosition();
      }
    };
    node.addEventListener('wheel', onWheel, { passive: false });
    return {
      destroy() {
        node.removeEventListener('wheel', onWheel);
      }
    };
  }

  /**
   * Re-centre after a layout change (container resize, page count, zoom).
   *
   * The caller owns the reactive tracking and passes the page to centre
   * explicitly — reading it here would make a plain page change compete
   * with an in-flight smooth scroll from the toolbar.
   *
   * `gainedGutter` says the page stopped fitting the viewport in this change,
   * so its row gained the panning gutter. That shifts the page right by half
   * the viewport, so that transition always realigns.
   */
  function recentreForLayoutChange(pageNumber: number, gainedGutter: boolean) {
    if (!ctx.container) return;
    if (gainedGutter) gutterGainedOn = pageNumber;
    cancelAnimationFrame(horizontalCenterFrame);
    horizontalCenterFrame = requestAnimationFrame(() => {
      const realign = gutterGainedOn === pageNumber;
      gutterGainedOn = null;
      const figure = figureForPage(pageNumber);
      const pageHost = figure ? pageHostForFigure(figure) : null;
      const shouldCenter =
        ctx.zoomMode === 'fit-width' ||
        !initialHorizontalCenterDone ||
        realign ||
        (pageHost ? pageFitsViewportWidth(pageHost) : false);
      if (shouldCenter && centerPageHorizontally(pageNumber)) {
        initialHorizontalCenterDone = true;
      }
    });
  }

  /** Drop the queued frames and the scroll timer (component teardown). */
  function cancelPending() {
    clearTimeout(scrollRestTimer);
    cancelAnimationFrame(scrollRestFrame);
    cancelAnimationFrame(horizontalCenterFrame);
  }

  return {
    setFixedZoom,
    setFitWidthZoom,
    zoomBy,
    toggleZoomMenu,
    jumpToPage,
    jumpedToPage,
    letGo,
    holdHere,
    holdWhile,
    hide,
    savedPlace,
    openAt,
    noteScroll,
    applyPageSize,
    targetScrollLeftForPage,
    recentreForLayoutChange,
    cancelPending,
    touchPinchZoom,
    ctrlWheelZoom
  };
}
