import { afterEach, describe, expect, it, vi } from 'vitest';
import * as Y from 'yjs';
import { createInkSaveController } from './save-controller';
import { flushPendingEditorSaves } from '$lib/editor/suspend-flush';
import { notificationState } from '$lib/notifications/store.svelte';

vi.mock('$lib/stores/tree.svelte', () => ({
  tree: { notesById: { ink: { title: 'Sketch' } } }
}));

afterEach(() => vi.useRealTimers());

function update(doc: Y.Doc, text: string) {
  const before = Y.encodeStateVector(doc);
  doc.getText('body').insert(doc.getText('body').length, text);
  return Y.encodeStateAsUpdate(doc, before);
}

describe('Ink save controller', () => {
  it('merges queued updates and drains edits made during a save on teardown', async () => {
    vi.useFakeTimers();
    const doc = new Y.Doc();
    const restored = new Y.Doc();
    let release!: () => void;
    const persist = vi.fn(async (_id: string, state: number[]) => {
      if (persist.mock.calls.length === 1)
        await new Promise<void>((resolve) => {
          release = resolve;
        });
      Y.applyUpdate(restored, new Uint8Array(state));
    });
    const controller = createInkSaveController({
      noteId: () => 'ink',
      canSave: () => true,
      encode: () => null,
      persist,
      onStatus: vi.fn()
    });
    controller.queue([update(doc, 'first')]);
    const first = controller.flush();
    controller.queue([update(doc, ' second')]);
    const closing = controller.destroy();
    doc.destroy();
    await Promise.resolve();
    await Promise.resolve();
    release();
    await Promise.all([first, closing]);
    expect(restored.getText('body').toString()).toBe('first second');
    expect(persist).toHaveBeenCalledTimes(2);
    restored.destroy();
  });

  it('rejects a reload flush on failure and retries the complete batch', async () => {
    vi.useFakeTimers();
    const doc = new Y.Doc();
    const restored = new Y.Doc();
    const persist = vi
      .fn()
      .mockRejectedValueOnce(new Error('disk full'))
      .mockImplementation(async (_id: string, state: number[]) => {
        Y.applyUpdate(restored, new Uint8Array(state));
      });
    const controller = createInkSaveController({
      noteId: () => 'ink',
      canSave: () => true,
      encode: () => null,
      persist,
      onStatus: vi.fn()
    });
    const stop = controller.subscribeSuspend();
    controller.queue([update(doc, 'recover me')]);
    await expect(flushPendingEditorSaves()).rejects.toThrow('disk full');
    await flushPendingEditorSaves();
    expect(restored.getText('body').toString()).toBe('recover me');
    stop();
    await controller.destroy();
    doc.destroy();
    restored.destroy();
  });

  it('keeps every stroke in the save to retry after closing on a failed one', async () => {
    const doc = new Y.Doc();
    const restored = new Y.Doc();
    let refuse!: (error: Error) => void;
    let noteId = 'ink';
    const persist = vi
      .fn()
      .mockImplementationOnce(
        () => new Promise((_, reject) => (refuse = reject))
      )
      .mockRejectedValueOnce(new Error('disk full'))
      .mockImplementation(async (_id: string, state: number[]) => {
        Y.applyUpdate(restored, new Uint8Array(state));
      });
    const controller = createInkSaveController({
      noteId: () => noteId,
      canSave: () => true,
      encode: () => null,
      persist,
      onStatus: vi.fn()
    });
    controller.queue([update(doc, 'first')]);
    const first = controller.flush().catch(() => {});
    await vi.waitFor(() => expect(persist).toHaveBeenCalledOnce());
    controller.queue([update(doc, ' second')]);
    const closing = controller.destroy();
    noteId = 'another note';
    refuse(new Error('disk full'));
    await Promise.all([first, closing]);
    await vi.waitFor(() => expect(notificationState.items).toHaveLength(1));

    await notificationState.items[0].onOpen?.();
    expect(restored.getText('body').toString()).toBe('first second');
    expect(persist.mock.lastCall?.[0]).toBe('ink');
    expect(notificationState.items).toEqual([]);
    doc.destroy();
    restored.destroy();
  });

  it('saves the strokes of an earlier save that failed before a clearing goes on', async () => {
    vi.useFakeTimers();
    const doc = new Y.Doc();
    const restored = new Y.Doc();
    let fail!: (error: Error) => void;
    let started!: () => void;
    const saving = new Promise<void>((resolve) => (started = resolve));
    const persist = vi.fn(async (_id: string, state: number[]) => {
      if (persist.mock.calls.length === 1)
        await new Promise<void>((_resolve, reject) => {
          fail = reject;
          started();
        });
      Y.applyUpdate(restored, new Uint8Array(state));
    });
    const controller = createInkSaveController({
      noteId: () => 'ink',
      canSave: () => true,
      encode: () => null,
      persist,
      onStatus: vi.fn()
    });
    controller.queue([update(doc, 'first')]);
    const autosave = controller.flush().catch(() => {});
    controller.queue([update(doc, ' second')]);
    const saved = controller.flushOnce();
    await saving;
    fail(new Error('disk full'));
    await saved;
    expect(restored.getText('body').toString()).toBe('first second');
    await autosave;
    await controller.destroy();
    doc.destroy();
    restored.destroy();
  });
});
