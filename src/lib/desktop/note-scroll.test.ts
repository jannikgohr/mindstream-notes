import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { keepNoteScroll } from './note-scroll';

const observers = new Set<FakeResizeObserver>();
class FakeResizeObserver {
  constructor(private callback: () => void) {}
  observe() {
    observers.add(this);
  }
  disconnect() {
    observers.delete(this);
  }
}
const resize = () => {
  for (const observer of [...observers]) observer['callback']();
};

const rect = (top: number, height: number) =>
  ({ top, bottom: top + height, height }) as DOMRect;

/**
 * An editor's pane, 500 px tall, over blocks of the given heights; happy-dom
 * has no layout. Mounting replaces whatever editor `root` held.
 */
function mountPane(root: HTMLElement, heights: number[]) {
  root.replaceChildren();
  const pane = document.createElement('div');
  pane.dataset.noteScroll = '';
  const host = document.createElement('div');
  pane.append(host);
  root.append(pane);
  const height = new WeakMap<Element, number>();
  const all = () => [...host.children].filter((c) => c.tagName === 'P');
  const total = () => all().reduce((sum, b) => sum + height.get(b)!, 0);
  let scrollTop = 0;
  const clamp = (value: number) =>
    Math.max(0, Math.min(value, Math.max(0, total() - 500)));
  Object.defineProperty(pane, 'scrollTop', {
    get: () => scrollTop,
    set: (value: number) => (scrollTop = clamp(value))
  });
  Object.defineProperty(pane, 'clientHeight', { get: () => 500 });
  Object.defineProperty(pane, 'scrollHeight', {
    get: () => Math.max(500, total())
  });
  pane.getBoundingClientRect = () => rect(0, 500);
  host.getBoundingClientRect = () => rect(-scrollTop, total());
  const block = (h: number) => {
    const b = document.createElement('p');
    height.set(b, h);
    b.getBoundingClientRect = () => {
      const above = all().slice(0, all().indexOf(b));
      const top = above.reduce((sum, a) => sum + height.get(a)!, 0);
      return rect(top - scrollTop, height.get(b)!);
    };
    return b;
  };
  const draw = (next: number[]) => {
    host.replaceChildren(...next.map(block));
    scrollTop = clamp(scrollTop);
  };
  draw(heights);
  return {
    pane,
    draw,
    /** Resizes a block in place, as an image that loads does. */
    grow(index: number, h: number) {
      height.set(host.children[index], h);
    },
    /** Adds a block without redrawing the others, as a peer's edit does. */
    insert(index: number, h: number) {
      host.insertBefore(block(h), host.children[index] ?? null);
    },
    /** The editor has drawn the note. */
    ready() {
      pane.dataset.noteScrollReady = '';
    }
  };
}

const hundreds = (count: number) => Array<number>(count).fill(100);

/** Scrolls as the user would and lets the keeper record it. */
async function userScroll(pane: HTMLElement, top: number) {
  pane.scrollTop = top;
  pane.dispatchEvent(new Event('scroll'));
  await new Promise((resolve) => requestAnimationFrame(resolve));
}

/** Settles after the keeper's own MutationObservers, registered earlier. */
function mutated(target: HTMLElement) {
  return new Promise<void>((resolve) => {
    const observer = new MutationObserver(() => {
      observer.disconnect();
      resolve();
    });
    observer.observe(target, {
      childList: true,
      subtree: true,
      attributes: true
    });
  });
}

let root: HTMLElement;
beforeEach(() => {
  vi.stubGlobal('ResizeObserver', FakeResizeObserver);
  root = document.createElement('div');
  document.body.append(root);
});
afterEach(() => {
  root.remove();
  observers.clear();
  vi.unstubAllGlobals();
});

describe('keepNoteScroll', () => {
  it('scrolls a rebuilt editor back once it has drawn the note', async () => {
    const keeper = keepNoteScroll(root);
    await userScroll(mountPane(root, hundreds(40)).pane, 2050);

    root.replaceChildren();
    keeper.restore();
    const added = mutated(root);
    const rebuilt = mountPane(root, []);
    await added;
    expect(rebuilt.pane.scrollTop).toBe(0);
    rebuilt.draw(hundreds(40));
    resize();
    expect(rebuilt.pane.scrollTop).toBe(2050);
    keeper.dispose();
  });

  it('keeps its place while content above it renders late, until the user acts', async () => {
    const keeper = keepNoteScroll(root);
    const withImage = hundreds(40);
    withImage[5] = 900;
    await userScroll(mountPane(root, withImage).pane, 2850);

    const rebuilt = mountPane(root, hundreds(40));
    rebuilt.ready();
    keeper.restore();
    expect(rebuilt.pane.scrollTop).toBe(2050);
    rebuilt.grow(5, 900);
    resize();
    expect(rebuilt.pane.scrollTop).toBe(2850);

    rebuilt.pane.dispatchEvent(new Event('keydown', { bubbles: true }));
    expect(observers.size).toBe(0);
    keeper.dispose();
  });

  it('keeps the same block when one is inserted above it', async () => {
    const keeper = keepNoteScroll(root);
    await userScroll(mountPane(root, hundreds(40)).pane, 2050);

    const rebuilt = mountPane(root, hundreds(40));
    rebuilt.ready();
    keeper.restore();
    rebuilt.insert(0, 300);
    resize();
    expect(rebuilt.pane.scrollTop).toBe(2350);

    keeper.stop();
    const again = mountPane(root, [300, ...hundreds(40)]);
    keeper.restore();
    expect(again.pane.scrollTop).toBe(2350);
    keeper.dispose();
  });

  it('keeps an inserted block in mind while content below it still renders', async () => {
    const keeper = keepNoteScroll(root);
    await userScroll(mountPane(root, hundreds(40)).pane, 2050);

    const rebuilt = mountPane(root, hundreds(40));
    for (let i = 21; i < 40; i++) rebuilt.grow(i, 0);
    rebuilt.ready();
    keeper.restore();
    rebuilt.insert(0, 100);
    resize();
    expect(rebuilt.pane.scrollTop).toBe(1700);

    keeper.stop();
    const again = mountPane(root, hundreds(41));
    keeper.restore();
    expect(again.pane.scrollTop).toBe(2150);
    keeper.dispose();
  });

  it('rides out content that shrinks for a moment', async () => {
    const keeper = keepNoteScroll(root);
    await userScroll(mountPane(root, hundreds(40)).pane, 2050);

    const rebuilt = mountPane(root, hundreds(40));
    rebuilt.ready();
    keeper.restore();
    for (let i = 25; i < 40; i++) rebuilt.grow(i, 0);
    resize();
    rebuilt.pane.dispatchEvent(new Event('scroll'));
    expect(rebuilt.pane.scrollTop).toBe(2000);
    for (let i = 25; i < 40; i++) rebuilt.grow(i, 100);
    resize();
    expect(rebuilt.pane.scrollTop).toBe(2050);
    keeper.dispose();
  });

  it('stays at the end of a note that lost its block, even when it grows back', async () => {
    const keeper = keepNoteScroll(root);
    await userScroll(mountPane(root, hundreds(40)).pane, 2050);

    const rebuilt = mountPane(root, hundreds(10));
    rebuilt.ready();
    keeper.restore();
    expect(rebuilt.pane.scrollTop).toBe(500);
    rebuilt.draw(hundreds(40));
    resize();
    expect(rebuilt.pane.scrollTop).toBe(500);
    keeper.restore();
    expect(rebuilt.pane.scrollTop).toBe(500);
    keeper.dispose();
  });

  it('reaches its block once content below it renders late', async () => {
    const keeper = keepNoteScroll(root);
    await userScroll(mountPane(root, hundreds(40)).pane, 2050);

    const rebuilt = mountPane(root, hundreds(40));
    for (let i = 21; i < 40; i++) rebuilt.grow(i, 0);
    rebuilt.ready();
    keeper.restore();
    expect(rebuilt.pane.scrollTop).toBe(1600);
    for (let i = 21; i < 40; i++) rebuilt.grow(i, 100);
    resize();
    expect(rebuilt.pane.scrollTop).toBe(2050);
    keeper.dispose();
  });

  it('forgets its place when the note shrinks to fit the pane', async () => {
    const keeper = keepNoteScroll(root);
    await userScroll(mountPane(root, hundreds(40)).pane, 2050);

    const rebuilt = mountPane(root, hundreds(3));
    rebuilt.ready();
    keeper.restore();
    expect(rebuilt.pane.scrollTop).toBe(0);
    rebuilt.draw(hundreds(40));
    keeper.restore();
    expect(rebuilt.pane.scrollTop).toBe(0);
    keeper.dispose();
  });

  it('waits for the editor to draw, but not once it says it has', async () => {
    const keeper = keepNoteScroll(root);
    await userScroll(mountPane(root, hundreds(40)).pane, 2050);

    const rebuilt = mountPane(root, []);
    keeper.restore();
    expect(observers.size).toBe(1);
    const flagged = mutated(rebuilt.pane);
    rebuilt.ready();
    await flagged;
    expect(observers.size).toBe(0);
    rebuilt.draw(hundreds(40));
    resize();
    expect(rebuilt.pane.scrollTop).toBe(0);
    keeper.dispose();
  });

  it('lets the user take over while the editor still loads', async () => {
    const keeper = keepNoteScroll(root);
    await userScroll(mountPane(root, hundreds(40)).pane, 2050);

    const rebuilt = mountPane(root, []);
    keeper.restore();
    rebuilt.pane.dispatchEvent(new Event('wheel', { bubbles: true }));
    rebuilt.draw(hundreds(40));
    resize();
    expect(rebuilt.pane.scrollTop).toBe(0);
    keeper.dispose();
  });

  it('keeps where something else scrolled to, such as a revealed heading', async () => {
    const keeper = keepNoteScroll(root);
    await userScroll(mountPane(root, hundreds(40)).pane, 2050);

    const rebuilt = mountPane(root, hundreds(40));
    keeper.restore();
    await userScroll(rebuilt.pane, 120);
    rebuilt.grow(0, 400);
    resize();
    expect(rebuilt.pane.scrollTop).toBe(120);

    const again = mountPane(root, hundreds(40));
    keeper.restore();
    expect(again.pane.scrollTop).toBe(120);
    keeper.dispose();
  });

  it('hands over to a scroll that lands in the same frame as a resize', async () => {
    const keeper = keepNoteScroll(root);
    await userScroll(mountPane(root, hundreds(40)).pane, 2050);

    const rebuilt = mountPane(root, hundreds(40));
    keeper.restore();
    rebuilt.pane.scrollTop = 3300;
    rebuilt.grow(39, 140);
    resize();
    expect(rebuilt.pane.scrollTop).toBe(3300);
    expect(observers.size).toBe(0);
    keeper.dispose();
  });

  it('hands over to a jump that lands before the editor has drawn', async () => {
    const keeper = keepNoteScroll(root);
    await userScroll(mountPane(root, hundreds(40)).pane, 2050);

    const rebuilt = mountPane(root, []);
    keeper.restore();
    rebuilt.draw(hundreds(40));
    rebuilt.pane.scrollTop = 900;
    resize();
    expect(rebuilt.pane.scrollTop).toBe(900);
    keeper.dispose();
  });

  it('stops restoring when the tab is hidden again', async () => {
    const keeper = keepNoteScroll(root);
    await userScroll(mountPane(root, hundreds(40)).pane, 2050);

    const rebuilt = mountPane(root, []);
    keeper.restore();
    keeper.stop();
    expect(observers.size).toBe(0);
    rebuilt.draw(hundreds(40));
    resize();
    expect(rebuilt.pane.scrollTop).toBe(0);
    keeper.dispose();
  });

  it('ignores a scroll event that lands after the tab was taken out', async () => {
    const keeper = keepNoteScroll(root);
    const { pane } = mountPane(root, hundreds(40));
    await userScroll(pane, 2050);

    root.remove();
    await userScroll(pane, 0);
    document.body.append(root);
    keeper.restore();
    expect(pane.scrollTop).toBe(2050);
    keeper.dispose();
  });

  it('passes over an absolutely placed handle in front of the text', async () => {
    const keeper = keepNoteScroll(root);
    const { pane } = mountPane(root, hundreds(40));
    const handle = document.createElement('div');
    handle.style.position = 'absolute';
    handle.getBoundingClientRect = () => rect(3000 - pane.scrollTop, 24);
    pane.querySelector('div')!.prepend(handle);
    await userScroll(pane, 2050);

    const rebuilt = mountPane(root, hundreds(40));
    keeper.restore();
    expect(rebuilt.pane.scrollTop).toBe(2050);
    keeper.dispose();
  });
});
