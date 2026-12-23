import { cleanup, render } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import ContextMenu from './ContextMenu.svelte';
import type { MenuItem } from './context-menu-types';

const items = [{ label: 'Rename', onSelect: vi.fn() }];

afterEach(() => {
  cleanup();
});

/** Find a rendered menu button by its visible label. */
function menuButton(label: string): HTMLButtonElement | undefined {
  return Array.from(
    document.querySelectorAll<HTMLButtonElement>('button[role="menuitem"]')
  ).find((b) => b.textContent?.trim().startsWith(label));
}

async function settle() {
  for (let i = 0; i < 5; i++) await tick();
}

async function openSubmenu(label: string) {
  menuButton(label)!.click();
  await settle();
}

function submenu(): HTMLElement | undefined {
  return document.querySelectorAll<HTMLElement>('[role="menu"]')[1];
}

/**
 * happy-dom has no layout. Give the root menu and its submenu fixed sizes,
 * and make every row report the root's left, right and top edges.
 */
function stubLayout({
  viewportWidth = 1280,
  viewportHeight = 800,
  rootWidth = 200,
  rootHeight = 100,
  submenuWidth = 200,
  submenuHeight = 100
}) {
  const saved = {
    width: window.innerWidth,
    height: window.innerHeight,
    offsetWidth: Object.getOwnPropertyDescriptor(
      HTMLElement.prototype,
      'offsetWidth'
    ),
    offsetHeight: Object.getOwnPropertyDescriptor(
      HTMLElement.prototype,
      'offsetHeight'
    ),
    rect: HTMLElement.prototype.getBoundingClientRect
  };
  window.innerWidth = viewportWidth;
  window.innerHeight = viewportHeight;
  const isSubmenu = (el: HTMLElement) =>
    !!el.parentElement?.closest('[role="menu"]');
  Object.defineProperty(HTMLElement.prototype, 'offsetWidth', {
    configurable: true,
    get(this: HTMLElement) {
      return isSubmenu(this) ? submenuWidth : rootWidth;
    }
  });
  Object.defineProperty(HTMLElement.prototype, 'offsetHeight', {
    configurable: true,
    get(this: HTMLElement) {
      return isSubmenu(this) ? submenuHeight : rootHeight;
    }
  });
  HTMLElement.prototype.getBoundingClientRect = function (this: HTMLElement) {
    const root = this.closest<HTMLElement>('[role="menu"]')!;
    const left = parseFloat(root.style.left);
    const top = parseFloat(root.style.top);
    return { left, right: left + rootWidth, top, bottom: top + 32 } as DOMRect;
  };
  return () => {
    window.innerWidth = saved.width;
    window.innerHeight = saved.height;
    if (saved.offsetWidth)
      Object.defineProperty(
        HTMLElement.prototype,
        'offsetWidth',
        saved.offsetWidth
      );
    if (saved.offsetHeight)
      Object.defineProperty(
        HTMLElement.prototype,
        'offsetHeight',
        saved.offsetHeight
      );
    HTMLElement.prototype.getBoundingClientRect = saved.rect;
  };
}

describe('ContextMenu layering', () => {
  it('uses the app overlay layer by default', () => {
    render(ContextMenu, {
      props: { x: 10, y: 10, items, onClose: vi.fn() }
    });

    expect(document.querySelector('[role="menu"]')?.className).toContain(
      'z-350'
    );
  });

  it('can render on the lower editor-local layer', () => {
    render(ContextMenu, {
      props: { x: 10, y: 10, items, layer: 'editor', onClose: vi.fn() }
    });

    expect(document.querySelector('[role="menu"]')?.className).toContain(
      'z-[250]'
    );
  });

  it('can render above a popover for attached submenus', () => {
    render(ContextMenu, {
      props: {
        x: 10,
        y: 10,
        items,
        layer: 'overlay',
        onClose: vi.fn()
      }
    });

    expect(document.querySelector('[role="menu"]')?.className).toContain(
      'z-[450]'
    );
  });
});

describe('ContextMenu submenu', () => {
  const parentItems: (MenuItem | 'separator')[] = [
    {
      label: 'Sharing',
      children: [{ label: 'Share folder…', onSelect: vi.fn() }]
    }
  ];

  it('opens a submenu when its parent is clicked', async () => {
    render(ContextMenu, {
      props: { x: 10, y: 10, items: parentItems, onClose: vi.fn() }
    });

    menuButton('Sharing')!.click();
    await Promise.resolve();

    expect(menuButton('Share folder…')).toBeDefined();
  });

  it('builds a lazy submenu when it opens, with the reason on refused rows', async () => {
    const buildChildren = vi.fn(() => [
      { id: 'a', label: 'Work', disabled: true, hint: 'Already here' },
      { id: 'b', label: 'Garden' }
    ]);
    render(ContextMenu, {
      props: {
        x: 10,
        y: 10,
        items: [{ label: 'Rename' }, { label: 'Move to', buildChildren }],
        onClose: vi.fn()
      }
    });
    await settle();
    expect(buildChildren).not.toHaveBeenCalled();
    expect(menuButton('Move to')?.getAttribute('aria-haspopup')).toBe('menu');

    await openSubmenu('Move to');

    expect(buildChildren).toHaveBeenCalledOnce();
    const work = menuButton('Work')!;
    expect(work.disabled).toBe(true);
    expect(work.getAttribute('aria-label')).toBe('Work');
    expect(
      document.getElementById(work.getAttribute('aria-describedby')!)
        ?.textContent
    ).toBe('Already here');
    expect(menuButton('Garden')?.disabled).toBe(false);
  });

  it('stays open when an option in a submenu is switched', async () => {
    let checked = $state(false);
    const onClose = vi.fn();
    render(ContextMenu, {
      props: {
        x: 10,
        y: 10,
        items: [
          {
            label: 'Export',
            children: [
              { label: 'PNG' },
              {
                label: 'Dark mode',
                get checked() {
                  return checked;
                },
                onSelect: () => (checked = !checked)
              }
            ]
          }
        ],
        onClose
      }
    });
    await openSubmenu('Export');
    const option = document.querySelector<HTMLElement>(
      '[role="menuitemcheckbox"]'
    )!;
    expect(option.textContent?.trim()).toBe('Dark mode');
    expect(option.getAttribute('aria-checked')).toBe('false');
    option.click();
    await settle();
    expect(option.getAttribute('aria-checked')).toBe('true');
    expect(onClose).not.toHaveBeenCalled();
    menuButton('PNG')!.click();
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('opens the submenu on the side its measured width fits', async () => {
    const restore = stubLayout({ submenuWidth: 300 });
    try {
      render(ContextMenu, {
        props: { x: 900, y: 100, items: parentItems, onClose: vi.fn() }
      });
      await openSubmenu('Sharing');

      // The row ends at 1100, so 300px no longer fit on the right.
      expect(submenu()?.style.left).toBe('596px');
      expect(submenu()?.style.top).toBe('95px');
      expect(submenu()?.className).not.toContain('invisible');
    } finally {
      restore();
    }
  });

  it('expands a submenu with a wide label in place when neither side fits', async () => {
    const restore = stubLayout({ viewportWidth: 700, submenuWidth: 240 });
    try {
      render(ContextMenu, {
        props: { x: 250, y: 100, items: parentItems, onClose: vi.fn() }
      });
      await openSubmenu('Sharing');

      expect(submenu()?.className).toBe('pl-6');
      expect(menuButton('Share folder…')).toBeDefined();
    } finally {
      restore();
    }
  });

  it('closes a flyout when the menu scrolls', async () => {
    const restore = stubLayout({});
    try {
      render(ContextMenu, {
        props: { x: 100, y: 100, items: parentItems, onClose: vi.fn() }
      });
      await openSubmenu('Sharing');
      expect(submenu()).toBeDefined();

      document
        .querySelector('[role="menu"]')!
        .dispatchEvent(new Event('scroll'));
      await settle();

      expect(submenu()).toBeUndefined();
    } finally {
      restore();
    }
  });

  it('moves the open menu back inside the window when the window shrinks', async () => {
    const restore = stubLayout({});
    try {
      render(ContextMenu, {
        props: { x: 900, y: 600, items: parentItems, onClose: vi.fn() }
      });
      await settle();
      const root = document.querySelector<HTMLElement>('[role="menu"]')!;
      expect(root.style.left).toBe('900px');

      window.innerWidth = 400;
      window.innerHeight = 300;
      window.dispatchEvent(new Event('resize'));
      await settle();

      expect(root.style.left).toBe('192px');
      expect(root.style.top).toBe('192px');
      expect(root.style.maxHeight).toBe('284px');
    } finally {
      restore();
    }
  });

  it('keeps the submenu open when a preceding focus/hover already opened it', async () => {
    // Reproduces the flake: focus (or pointerenter) opens the submenu, then the
    // click must NOT toggle it shut. A click that reaches a parent always leaves
    // its submenu open, whatever order the events landed in.
    render(ContextMenu, {
      props: { x: 10, y: 10, items: parentItems, onClose: vi.fn() }
    });

    const sharing = menuButton('Sharing')!;
    sharing.dispatchEvent(new FocusEvent('focus'));
    await Promise.resolve();
    sharing.click();
    await Promise.resolve();

    expect(menuButton('Share folder…')).toBeDefined();
  });
});

describe('ContextMenu shortcuts and destructive styling', () => {
  it('invokes the advertised Delete action from the keyboard', () => {
    const onSelect = vi.fn();
    const onClose = vi.fn();
    render(ContextMenu, {
      props: {
        x: 10,
        y: 10,
        items: [
          {
            label: 'Delete',
            shortcut: 'Del',
            destructive: true,
            onSelect
          }
        ],
        onClose
      }
    });

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Delete' }));

    expect(onSelect).toHaveBeenCalledOnce();
    expect(onClose).toHaveBeenCalledOnce();
  });
});
