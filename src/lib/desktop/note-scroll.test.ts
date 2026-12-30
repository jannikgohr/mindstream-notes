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

/** Block texts: the same note drawn again gives the same block the same text. */
const texts = (count: number, from = 0) =>
  Array.from({ length: count }, (_, i) => `block ${from + i}`);

/**
 * An editor's pane, 500 px tall, over blocks of the given heights; happy-dom
 * has no layout. Mounting replaces whatever editor `root` held.
 */
function mountPane(
  root: HTMLElement,
  heights: number[],
  labels = texts(heights.length),
  kind = ''
) {
  root.replaceChildren();
  const pane = document.createElement('div');
  pane.dataset.noteScroll = kind;
  const host = document.createElement('div');
  pane.append(host);
  root.append(pane);
  const height = new WeakMap<Element, number>();
  const all = () =>
    [...host.children].filter((c) =>
      ['P', 'H2', 'BLOCKQUOTE'].includes(c.tagName)
    );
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
  /** A label that starts with `>` makes a quote around a paragraph, one
   *  that starts with `#` a heading. */
  const block = (h: number, label: string) => {
    const quote = label.startsWith('>');
    const heading = label.startsWith('#');
    const b = document.createElement(
      quote ? 'blockquote' : heading ? 'h2' : 'p'
    );
    if (heading) b.textContent = label.slice(1);
    else if (quote) {
      const inner = document.createElement('p');
      inner.textContent = label.slice(1);
      inner.getBoundingClientRect = () => b.getBoundingClientRect();
      b.append(inner);
    } else b.textContent = label;
    height.set(b, h);
    b.getBoundingClientRect = () => {
      const above = all().slice(0, all().indexOf(b));
      const top = above.reduce((sum, a) => sum + height.get(a)!, 0);
      return rect(top - scrollTop, height.get(b)!);
    };
    return b;
  };
  const draw = (next: number[], labels = texts(next.length)) => {
    host.replaceChildren(...next.map((h, i) => block(h, labels[i])));
    scrollTop = clamp(scrollTop);
  };
  draw(heights, labels);
  return {
    pane,
    draw,
    /** Resizes a block in place, as an image that loads does. */
    grow(index: number, h: number) {
      height.set(host.children[index], h);
    },
    /** Adds a block without redrawing the others, as a peer's edit does. */
    insert(index: number, h: number, label = 'inserted') {
      host.insertBefore(block(h, label), host.children[index] ?? null);
    },
    /** Takes blocks out without redrawing the others. */
    remove(index: number, count: number) {
      for (let i = 0; i < count; i++) host.children[index].remove();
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
    const again = mountPane(
      root,
      [300, ...hundreds(40)],
      ['inserted', ...texts(40)]
    );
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
    const again = mountPane(root, hundreds(41), ['inserted', ...texts(40)]);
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

  it('finds its block again when blocks above it went while the tab was hidden', async () => {
    const keeper = keepNoteScroll(root);
    const shown = mountPane(root, hundreds(40));
    await userScroll(shown.pane, 2050);

    keeper.stop();
    shown.remove(0, 3);
    keeper.restore();
    expect(shown.pane.scrollTop).toBe(1750);

    keeper.stop();
    const rebuilt = mountPane(root, hundreds(35), texts(35, 5));
    rebuilt.ready();
    keeper.restore();
    expect(rebuilt.pane.scrollTop).toBe(1550);
    keeper.dispose();
  });

  it('finds its block when the editor redrew its element with other text', async () => {
    const keeper = keepNoteScroll(root);
    const shown = mountPane(root, hundreds(40));
    shown.ready();
    await userScroll(shown.pane, 2050);

    keeper.stop();
    shown.remove(0, 10);
    const host = shown.pane.firstElementChild!;
    host.children[10].textContent = 'block 30';
    host.children[20].textContent = 'block 20';
    keeper.restore();
    expect(shown.pane.scrollTop).toBe(2050);
    keeper.dispose();
  });

  it('tells apart blocks that only differ at the end', async () => {
    const keeper = keepNoteScroll(root);
    const labels = texts(40);
    const opening = 'The same long opening. '.repeat(20);
    labels[20] = `${opening}First.`;
    labels[21] = `${opening}Second.`;
    await userScroll(mountPane(root, hundreds(40), labels).pane, 2050);

    const rebuilt = mountPane(root, hundreds(39), labels.slice(1));
    rebuilt.ready();
    keeper.restore();
    expect(rebuilt.pane.scrollTop).toBe(1950);
    keeper.dispose();
  });

  it('tells a heading from a paragraph with the same text', async () => {
    const keeper = keepNoteScroll(root);
    const labels = texts(40);
    labels[20] = '#Summary';
    labels[21] = 'Summary';
    await userScroll(mountPane(root, hundreds(40), labels).pane, 2050);

    const rebuilt = mountPane(root, hundreds(39), labels.slice(1));
    rebuilt.ready();
    keeper.restore();
    expect(rebuilt.pane.scrollTop).toBe(1950);
    keeper.dispose();
  });

  it('finds a quote whose path now ends in a paragraph', async () => {
    const keeper = keepNoteScroll(root);
    const labels = texts(40);
    labels[20] = '>a quote';
    await userScroll(mountPane(root, hundreds(40), labels).pane, 2050);

    const rebuilt = mountPane(root, hundreds(38), labels.slice(2));
    rebuilt.ready();
    keeper.restore();
    expect(rebuilt.pane.scrollTop).toBe(1850);
    keeper.dispose();
  });

  it('finds its block past the end of where it was', async () => {
    const keeper = keepNoteScroll(root);
    await userScroll(mountPane(root, hundreds(40)).pane, 3050);

    const rebuilt = mountPane(root, hundreds(25), texts(25, 15));
    keeper.restore();
    expect(rebuilt.pane.scrollTop).toBe(0);
    const flagged = mutated(rebuilt.pane);
    rebuilt.ready();
    await flagged;
    expect(rebuilt.pane.scrollTop).toBe(1550);
    keeper.dispose();
  });

  it('finds its block again below blocks added while the tab was hidden', async () => {
    const keeper = keepNoteScroll(root);
    await userScroll(mountPane(root, hundreds(40)).pane, 2050);

    const rebuilt = mountPane(root, hundreds(42), [
      'new 1',
      'new 2',
      ...texts(40)
    ]);
    rebuilt.ready();
    keeper.restore();
    expect(rebuilt.pane.scrollTop).toBe(2250);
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

  it('leaves a remounted pane that keeps its own line to its editor', async () => {
    const keeper = keepNoteScroll(root);
    await userScroll(
      mountPane(root, hundreds(40), undefined, 'line').pane,
      2050
    );

    const rebuilt = mountPane(root, hundreds(40), undefined, 'line');
    keeper.restore(true);
    expect(rebuilt.pane.scrollTop).toBe(0);
    expect(observers.size).toBe(0);
    keeper.restore();
    expect(rebuilt.pane.scrollTop).toBe(2050);
    keeper.dispose();
  });
});
