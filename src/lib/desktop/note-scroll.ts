/**
 * Keeps a note tab's scroll position while the tab is hidden. Dockview takes
 * a hidden tab's content out of the page, which resets its scroll, and a
 * hibernated tab's editor is built anew. The editor marks its scrolling pane
 * with `data-note-scroll`, and with `data-note-scroll-ready` once it has
 * drawn the note. A pane marked `data-note-scroll="line"` restores itself
 * after a remount, see `editor/folio/scroll-anchor.ts`.
 *
 * The position is the element at the pane's top, as a path of child indices
 * from the pane, and how far below the top it starts. A rebuilt editor draws
 * the same note the same way, and an image or diagram that renders late
 * above the element moves the element, not the pixel offset. WebKit has no
 * scroll anchoring to make up for that, so until the user acts the restore
 * keeps the element in place itself. Edits made while the tab was hidden can
 * move the element along the path, so it is also known by its text.
 */

const userInput = ['wheel', 'pointerdown', 'touchstart', 'keydown'] as const;

interface Kept {
  /** The element itself while the editor keeps it, for a plain tab switch. */
  node: WeakRef<Element>;
  path: number[];
  tag: string;
  text: string;
  below: number;
  /** Where the pane was, for a note that has no such element any more. */
  top: number;
}

const textOf = (node: Element) => (node.textContent ?? '').trim();
const holds = (node: Element, kept: Kept) =>
  node.tagName === kept.tag && textOf(node) === kept.text;

/** Block children in the flow, which keep to document order. An editor
 *  places its handles and menus absolutely, and they come and go, as do the
 *  spans its decorations add inside a paragraph. */
function blocks(node: Element): Element[] {
  return [...node.children].filter((child) => {
    const { position, display } = getComputedStyle(child);
    return (
      position !== 'absolute' &&
      position !== 'fixed' &&
      !display.startsWith('inline')
    );
  });
}

function capture(pane: HTMLElement): Kept {
  const y = pane.getBoundingClientRect().top;
  const path: number[] = [];
  let children = blocks(pane);
  let node: Element = pane;
  let below = 0;
  // Down to the smallest element that straddles the top, or the first below.
  while (children.length > 0) {
    const i = children.findIndex((child) => {
      const box = child.getBoundingClientRect();
      return box.height > 0 && box.bottom > y;
    });
    if (i < 0) break;
    path.push(i);
    node = children[i];
    below = node.getBoundingClientRect().top - y;
    if (below >= 0) break;
    children = blocks(node);
  }
  return {
    node: new WeakRef(node),
    path,
    tag: node.tagName,
    text: textOf(node),
    below,
    top: pane.scrollTop
  };
}

/** Null while the editor hasn't drawn that far, `gone` when the note no
 *  longer reaches it. */
function resolve(pane: HTMLElement, path: number[]): Element | null | 'gone' {
  let node: Element = pane;
  for (const i of path) {
    const children = blocks(node);
    if (children.length === 0) return null;
    if (i >= children.length) return 'gone';
    node = children[i];
  }
  return node;
}

/** The kept element while it holds its text, or the one of its kind with
 *  its text nearest to where its path leads: edits can move it, and an
 *  editor can reuse it for another block. Short of a match, the kept
 *  element, or what the path leads to. Null while a note that isn't drawn
 *  may still show it. */
function locate(
  pane: HTMLElement,
  kept: Kept,
  ready: boolean
): Element | null | 'gone' {
  const deref = kept.node.deref();
  const node = deref?.isConnected && pane.contains(deref) ? deref : null;
  if (node && holds(node, kept)) return node;
  const found = resolve(pane, kept.path);
  const fallback = node ?? found;
  if (!kept.text) return fallback;
  if (found instanceof Element && holds(found, kept)) return found;
  if (!ready) return node;
  let level: Element[] = [pane];
  for (let depth = 0; depth < kept.path.length; depth++)
    level = level.flatMap(blocks);
  const from =
    fallback instanceof Element ? level.indexOf(fallback) : level.length;
  let best: Element | null | 'gone' = fallback;
  let distance = Infinity;
  for (const [i, candidate] of level.entries()) {
    if (Math.abs(i - from) >= distance || !holds(candidate, kept)) continue;
    best = candidate;
    distance = Math.abs(i - from);
  }
  return best;
}

/** Where `node` sits below `pane`, as `resolve` reads it. */
function pathOf(pane: HTMLElement, node: Element): number[] {
  const path: number[] = [];
  for (let at = node; at !== pane && at.parentElement; at = at.parentElement)
    path.unshift(blocks(at.parentElement).indexOf(at));
  return path;
}

export function keepNoteScroll(root: HTMLElement) {
  let kept: Kept | null = null;
  let frame = 0;
  let stopRestore: (() => void) | null = null;
  const pane = () => root.querySelector<HTMLElement>('[data-note-scroll]');
  const record = (el: HTMLElement) => {
    kept = el.scrollTop === 0 ? null : capture(el);
  };

  const onScroll = (event: Event) => {
    if (stopRestore || event.target !== pane()) return;
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(() => {
      const el = pane();
      // A queued event can land after Dockview took the pane out.
      if (!stopRestore && el?.isConnected) record(el);
    });
  };
  const onInput = () => stopRestore?.();
  root.addEventListener('scroll', onScroll, true);
  for (const type of userInput) root.addEventListener(type, onInput, true);

  /** Scrolls back to the kept position, again each time the content changes
   *  size, until the user acts, anything else scrolls the pane, or the drawn
   *  note turns out not to have that block. A remounted editor loads its
   *  code first, so its pane comes later. */
  function restore(remounted = false) {
    stopRestore?.();
    if (!kept) return;
    const target = kept;
    const start = (el: HTMLElement) => {
      if (!(remounted && el.dataset.noteScroll === 'line'))
        scrollBack(el, target);
    };
    const el = pane();
    if (el) return start(el);
    const waiting = new MutationObserver(() => {
      const el = pane();
      if (!el) return;
      stop();
      start(el);
    });
    const stop = () => {
      waiting.disconnect();
      if (stopRestore === stop) stopRestore = null;
    };
    stopRestore = stop;
    waiting.observe(root, { childList: true, subtree: true });
  }

  function scrollBack(el: HTMLElement, target: Kept) {
    // Anything that moves the pane before the first placement is not ours.
    let set = el.scrollTop;
    let anchor: Element | null = null;
    const ready = () => el.dataset.noteScrollReady !== undefined;
    /** Whether anything else scrolled the pane since the restore did. It
     *  can show first in a resize: an editor scrolls in its measure frame. */
    const scrolledElsewhere = () => {
      if (el.scrollTop === set) return false;
      // Content that shrank for a moment, as a re-rendering diagram does.
      const max = el.scrollHeight - el.clientHeight;
      return el.scrollTop > set || el.scrollTop < max - 1;
    };
    const settle = () => {
      stop();
      record(el);
    };
    const apply = () => {
      if (scrolledElsewhere()) return settle();
      // The same element while it stays, so edits above it don't move it.
      if (!anchor?.isConnected || !el.contains(anchor)) {
        const found = locate(el, target, ready());
        anchor = found instanceof Element ? found : null;
        if (!anchor) {
          // Not drawn yet, or the note no longer has that block.
          if (found === null && !ready()) return;
          el.scrollTop = target.top;
          return settle();
        }
      }
      const want =
        el.scrollTop +
        anchor.getBoundingClientRect().top -
        el.getBoundingClientRect().top -
        target.below;
      el.scrollTop = want;
      set = el.scrollTop;
      // The next restore starts from this element, wherever edits moved it.
      // Short of it, the content below may not be drawn yet, so it keeps
      // the offset.
      kept = {
        ...target,
        node: new WeakRef(anchor),
        path: pathOf(el, anchor),
        tag: anchor.tagName,
        text: textOf(anchor)
      };
    };
    const onPaneScroll = () => {
      if (scrolledElsewhere()) settle();
    };
    const observer = new ResizeObserver(apply);
    const readiness = new MutationObserver(apply);
    const stop = () => {
      observer.disconnect();
      readiness.disconnect();
      el.removeEventListener('scroll', onPaneScroll);
      if (stopRestore === stop) stopRestore = null;
    };
    stopRestore = stop;
    el.addEventListener('scroll', onPaneScroll);
    observer.observe(el);
    for (const child of el.children) observer.observe(child);
    readiness.observe(el, {
      attributes: true,
      attributeFilter: ['data-note-scroll-ready']
    });
    apply();
  }

  return {
    /** When the tab is shown, or `remounted` with a new editor. */
    restore,
    /** When the tab is hidden. */
    stop: () => stopRestore?.(),
    dispose() {
      stopRestore?.();
      cancelAnimationFrame(frame);
      root.removeEventListener('scroll', onScroll, true);
      for (const type of userInput)
        root.removeEventListener(type, onInput, true);
    }
  };
}
