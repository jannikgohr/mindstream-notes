import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const crepe = vi.hoisted(() => ({ historyCrepe: vi.fn() }));
vi.mock('./history/readonly-crepe', async (importOriginal) => {
  const original =
    await importOriginal<typeof import('./history/readonly-crepe')>();
  crepe.historyCrepe.mockImplementation(original.historyCrepe);
  return { ...original, historyCrepe: crepe.historyCrepe };
});

import NoteHistoryModal from './NoteHistoryModal.svelte';

// See FileExplorer.svelte.test.ts.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

const LARGE = 'word '.repeat(9000);

describe('NoteHistoryModal', () => {
  let frames: FrameRequestCallback[];
  let errors: ReturnType<typeof vi.spyOn>;
  beforeEach(() => {
    frames = [];
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) =>
      frames.push(callback)
    );
    errors = vi.spyOn(console, 'error').mockImplementation(() => {});
    crepe.historyCrepe.mockClear();
  });
  afterEach(() => {
    cleanup();
    errors.mockRestore();
    vi.unstubAllGlobals();
  });

  const paint = () => {
    for (const callback of frames.splice(0)) callback(0);
  };
  const open = (currentMarkdown: string, oldMarkdown: string) =>
    render(NoteHistoryModal, {
      created: '2026-11-20T10:00:00Z',
      currentMarkdown,
      oldMarkdown,
      onClose: () => {},
      onRestore: () => {}
    });
  const restore = () =>
    screen.getByRole<HTMLButtonElement>('button', {
      name: 'Restore this version'
    });
  const restorable = () =>
    vi.waitFor(() => expect(restore().disabled).toBe(false));

  it('offers Restore once a large comparison is drawn', async () => {
    // Neither text is large on its own.
    const half = LARGE.slice(0, LARGE.length / 2);
    open(`${half}now`, `${half}then`);

    expect(screen.getByText('Loading…')).toBeTruthy();
    expect(restore().disabled).toBe(true);
    expect(crepe.historyCrepe).not.toHaveBeenCalled();

    paint();
    await restorable();
    expect(document.querySelector('.diff-ins')).toBeTruthy();
    expect(screen.queryByText('Loading…')).toBeNull();
  });

  it('draws a small comparison without waiting for a frame', async () => {
    open('now', 'then');

    await restorable();
    expect(document.querySelector('.diff-ins')).toBeTruthy();
  });

  it('offers Restore for a version that equals the note', async () => {
    open(LARGE, LARGE);
    paint();

    await restorable();
    expect(
      screen.getByText('No differences from the current note.')
    ).toBeTruthy();
  });

  it('offers Restore when the comparison failed', async () => {
    crepe.historyCrepe.mockImplementationOnce(() => {
      throw new Error('no editor');
    });
    open('now', 'then');

    await restorable();
    expect(
      screen.getByText("Couldn't render the visual diff for this version.")
    ).toBeTruthy();
    expect(screen.queryByText('Loading…')).toBeNull();
    expect(errors).toHaveBeenCalledTimes(1);
  });

  it('offers Restore in another tab chosen while the comparison loads', async () => {
    open(LARGE, `${LARGE}then`);

    await fireEvent.click(screen.getByRole('tab', { name: 'Current note' }));
    expect(restore().disabled).toBe(true);

    paint();
    await restorable();
    expect(document.querySelector('.milkdown-readonly')?.textContent).toContain(
      LARGE.trim()
    );
    expect(crepe.historyCrepe).toHaveBeenCalledTimes(1);
    expect(errors).not.toHaveBeenCalled();
  });

  it('builds no editor when closed while it loads', async () => {
    const { unmount } = open(LARGE, `${LARGE}then`);
    unmount();

    paint();
    await new Promise((resolve) => setTimeout(resolve));
    expect(crepe.historyCrepe).not.toHaveBeenCalled();
    expect(errors).not.toHaveBeenCalled();
  });

  it('holds Restore back again until a renewed comparison is drawn', async () => {
    const { rerender } = open(LARGE, `${LARGE}then`);
    paint();
    await restorable();

    await rerender({ currentMarkdown: `${LARGE}now`, renewed: true });

    expect(restore().disabled).toBe(true);
    expect(document.activeElement?.getAttribute('role')).toBe('status');
    expect(screen.getByText('Loading…')).toBeTruthy();
    paint();
    await restorable();
  });
});
