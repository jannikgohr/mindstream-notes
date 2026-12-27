import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke }));

import {
  captureCurrentNoteVersion,
  drawingSaveInkState,
  loadNote,
  saveNote,
  syncNow
} from '$lib/api';
import { createSaveScheduler } from '$lib/editor/save-scheduler';
import { rememberReplacedNote } from '$lib/notes/replaced-ids';
import { markVaultReady } from '$lib/storage/vault-access.svelte';

const note = (id: string) => ({
  id,
  parent_collection_id: null,
  title: 'Note',
  position: 0,
  created: '2026-01-01T00:00:00Z',
  modified: '2026-01-01T00:00:00Z',
  tags: [],
  trashed: false,
  favourite: false,
  pushed: false,
  note_kind: 'markdown',
  body: '',
  yrs_state: []
});

/** The commands the app got, and how to answer each. */
let sent: string[];
let answers: Array<(value: unknown) => void>;
const settle = () => vi.advanceTimersByTimeAsync(1);

beforeEach(() => {
  vi.useFakeTimers();
  Object.defineProperty(window, '__TAURI_INTERNALS__', {
    value: {},
    configurable: true
  });
  markVaultReady();
  sent = [];
  answers = [];
  invoke.mockReset().mockImplementation(
    (command: string) =>
      new Promise((resolve) => {
        sent.push(command);
        answers.push(resolve);
      })
  );
});

afterEach(() => vi.useRealTimers());

describe('reading a note while a save of it is on its way', () => {
  it('waits for the save, and only for that note', async () => {
    void saveNote({ id: 'a', body: 'typed' });
    void drawingSaveInkState('b', [1]);
    void loadNote('a');
    void loadNote('b');
    void loadNote('c');
    await settle();
    const loaded = () =>
      invoke.mock.calls.flatMap(([command, args]) =>
        command === 'load_note' ? [args.id] : []
      );
    expect(loaded()).toEqual(['c']);
    answers[sent.indexOf('save_note')](note('a'));
    await settle();
    expect(loaded()).toEqual(['c', 'a']);
    answers[sent.indexOf('drawing_save_ink_state')](null);
    await settle();
    expect(loaded()).toEqual(['c', 'a', 'b']);
  });

  it('sees the last save of an editor that closed during an earlier one', async () => {
    let body = 'first';
    const editor = createSaveScheduler({
      canSave: () => true,
      capture: () => {
        const captured = body;
        return () => saveNote({ id: 'a', body: captured }).then(() => {});
      }
    });
    void editor.saveNow();
    await settle();
    body = 'last';
    editor.schedule();
    void editor.destroy();
    const opened = loadNote('a');
    answers[0](note('a'));
    await settle();
    expect(sent).toEqual(['save_note', 'save_note']);
    expect(invoke.mock.calls[1][1].input.body).toBe('last');
    answers[1](note('a'));
    await settle();
    expect(sent.at(-1)).toBe('load_note');
    answers[2](note('a'));
    expect((await opened).id).toBe('a');
  });

  it('sends the saves of one note one after the other', async () => {
    void saveNote({ id: 'a', title: 'First' });
    void saveNote({ id: 'a', title: 'Second' });
    void saveNote({ id: 'b', title: 'Other' });
    void loadNote('a');
    await settle();
    const titles = () =>
      invoke.mock.calls.flatMap(([, args]) => args.input?.title ?? []);
    expect(titles()).toEqual(['First', 'Other']);
    answers[0](note('a'));
    await settle();
    expect(titles()).toEqual(['First', 'Other', 'Second']);
    expect(sent).not.toContain('load_note');
    answers[1](note('b'));
    answers[2](note('a'));
    await settle();
    expect(sent.at(-1)).toBe('load_note');
  });

  it('sends a save that waited to the copy a sync made meanwhile', async () => {
    void saveNote({ id: 'old', body: 'one', base_revision: 1 });
    void saveNote({ id: 'old', body: 'two', base_revision: 1 });
    void drawingSaveInkState('old', [1]);
    await settle();
    rememberReplacedNote('old', 'copy');
    void saveNote({ id: 'copy', body: 'three', base_revision: 7 });
    void loadNote('copy');
    await settle();
    expect(sent).toEqual(['save_note']);
    for (let n = 0; n < 4; n++) {
      answers[n](sent[n] === 'save_note' ? note('copy') : null);
      await settle();
    }
    expect(invoke.mock.calls.slice(1)).toEqual([
      ['save_note', { input: { id: 'copy', body: 'two' } }],
      ['drawing_save_ink_state', { noteId: 'copy', yrsState: [1] }],
      ['save_note', { input: { id: 'copy', body: 'three', base_revision: 7 } }],
      ['load_note', { id: 'copy' }]
    ]);
    answers[4](note('copy'));
  });

  it('holds for a version of the saved state and for a sync', async () => {
    void saveNote({ id: 'a', body: 'typed' });
    void captureCurrentNoteVersion('a', 'edited');
    void syncNow().catch(() => {});
    await settle();
    expect(sent).toEqual(['save_note']);
    answers[0](note('a'));
    await settle();
    expect(sent.slice(1).sort()).toEqual([
      'capture_current_note_version',
      'sync_now'
    ]);
  });

  it('goes ahead when the save fails', async () => {
    invoke.mockRejectedValueOnce(new Error('disk full'));
    const save = saveNote({ id: 'a', body: 'typed' });
    void loadNote('a');
    await expect(save).rejects.toThrow('disk full');
    await settle();
    expect(sent).toEqual(['load_note']);
  });
});
