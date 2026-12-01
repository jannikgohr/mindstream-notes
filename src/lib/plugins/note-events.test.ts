import { afterEach, describe, expect, it, vi } from 'vitest';

const api = vi.hoisted(() => ({
  pending: vi.fn(),
  commit: vi.fn(),
  run: vi.fn(),
  apply: vi.fn(async () => true),
  active: vi.fn(async (): Promise<string | null> => null)
}));

vi.mock('$lib/api/plugin-events', () => ({
  pluginEventsPending: api.pending,
  pluginEventsCommit: api.commit
}));
vi.mock('./run-script', () => ({
  browserPluginSettings: () => ({ endpoint: 'http://localhost' }),
  runBrowserExport: async (...args: unknown[]) => ({
    output: await api.run(...args),
    effects: { jobs: [], texts: [] }
  })
}));
vi.mock('./jobs', () => ({ applyEffects: api.apply }));
vi.mock('$lib/api/plugin-jobs', () => ({ inkActiveRecognizer: api.active }));

import { deliverNoteEvents } from './note-events';
import {
  registerPlugin,
  resetPluginRegistry,
  setPluginEnabled
} from './registry.svelte';

function watcher(id: string): Record<string, unknown> {
  return {
    manifestVersion: 2,
    id,
    name: 'Watcher',
    version: '1.0.0',
    runtime: 'wasm',
    entry: 'plugin.wasm',
    permissions: ['notes.watch'],
    contributes: {
      noteEvents: [
        {
          on: 'note.changed',
          export: 'noteChanged',
          noteKinds: ['ink'],
          settleMs: 5000
        }
      ]
    }
  };
}

afterEach(() => {
  resetPluginRegistry();
  vi.clearAllMocks();
});

describe('deliverNoteEvents', () => {
  it('delivers in order and moves past a change whose handler failed', async () => {
    registerPlugin(watcher('com.example.watcher'));
    registerPlugin(watcher('com.example.off'), { enabled: false });
    registerPlugin(watcher('com.example.ungranted'), { granted: [] });
    const changes = [
      { noteId: 'a', kind: 'ink', revision: 3 },
      { noteId: 'b', kind: 'ink', revision: 5 }
    ];
    api.pending.mockResolvedValue({ generation: 'g', changes });
    api.run.mockRejectedValueOnce(new Error('plugin failed'));
    vi.spyOn(console, 'warn').mockImplementation(() => {});

    await deliverNoteEvents();

    expect(api.pending.mock.calls).toEqual([
      [
        'com.example.watcher',
        'noteChanged',
        { endpoint: 'http://localhost' },
        ['ink'],
        5000,
        50
      ]
    ]);
    expect(api.run.mock.calls).toEqual([
      ['com.example.watcher', 'noteChanged', changes[0], { noteId: 'a' }],
      ['com.example.watcher', 'noteChanged', changes[1], { noteId: 'b' }]
    ]);
    expect(api.commit.mock.calls).toEqual([
      ['com.example.watcher', 'noteChanged', 'g', 3],
      ['com.example.watcher', 'noteChanged', 'g', 5]
    ]);
  });

  it('keeps an event whose plugin was turned off before it ran', async () => {
    registerPlugin(watcher('com.example.watcher'));
    api.pending.mockResolvedValue({
      generation: 'g',
      changes: [
        { noteId: 'a', kind: 'ink', revision: 3 },
        { noteId: 'b', kind: 'ink', revision: 5 }
      ]
    });
    api.run.mockImplementation(async () => {
      setPluginEnabled('com.example.watcher', false);
      throw new Error('plugin com.example.watcher is not enabled');
    });

    await deliverNoteEvents();

    expect(api.run).toHaveBeenCalledTimes(1);
    expect(api.commit).not.toHaveBeenCalled();
  });

  it('keeps an event whose jobs did not fit in the queue', async () => {
    registerPlugin(watcher('com.example.watcher'));
    api.pending.mockResolvedValue({
      generation: 'g',
      changes: [{ noteId: 'a', kind: 'ink', revision: 3 }]
    });
    api.apply.mockResolvedValueOnce(false);

    await deliverNoteEvents();

    expect(api.commit).not.toHaveBeenCalled();
  });

  it('starts a recognizer over when it becomes the active one', async () => {
    const recognizer = watcher('com.example.recognizer');
    recognizer.permissions = ['notes.watch', 'ink.writeRecognizedText'];
    registerPlugin(recognizer);
    api.pending.mockResolvedValue({ generation: 'g', changes: [] });
    api.active.mockResolvedValueOnce('com.example.recognizer');

    await deliverNoteEvents();

    expect(api.pending.mock.calls[0][2]).toEqual({
      endpoint: 'http://localhost',
      $activeRecognizer: true
    });
  });
});
