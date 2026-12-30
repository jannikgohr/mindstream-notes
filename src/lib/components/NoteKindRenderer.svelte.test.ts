import { cleanup, render } from '@testing-library/svelte';
import { flushSync } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  registerPlugin,
  resetPluginRegistry,
  setPluginEnabled
} from '$lib/plugins/registry.svelte';

const loadNoteKindComponent = vi.fn();

// Keep the real kind → loader selection, which reads the plugin registry, but
// never resolve so no editor module is imported.
vi.mock('./note-editor/lazy-components', async (importOriginal) => {
  const actual =
    await importOriginal<typeof import('./note-editor/lazy-components')>();
  return {
    ...actual,
    loadNoteKindComponent: (kind: string | null | undefined) => {
      actual.noteKindLoader(kind);
      loadNoteKindComponent(kind);
      return new Promise(() => {});
    }
  };
});

import { FOLIO_EDITOR } from './note-editor/lazy-components';
import NoteKindRenderer from './NoteKindRenderer.svelte';
import { tree } from '$lib/stores/tree.svelte';
import type { NoteSummary } from '$lib/api';

const PLUGIN_KIND = 'plugin.com.example.kinds.document';

function kindManifest(version = '1.0.0'): Record<string, unknown> {
  return {
    manifestVersion: 2,
    id: 'com.example.kinds',
    name: 'Kinds',
    version,
    runtime: 'wasm',
    entry: 'plugin.wasm',
    permissions: ['notes.create'],
    contributes: {
      noteKinds: [
        {
          id: 'document',
          labelKey: 'notes.document',
          render: { export: 'renderDocument' }
        }
      ]
    }
  };
}

beforeEach(() => {
  loadNoteKindComponent.mockReset();
});

afterEach(() => {
  cleanup();
  resetPluginRegistry();
  tree.notesById = {};
});

function summary(newer: boolean): NoteSummary {
  return {
    id: 'n1',
    parent_collection_id: null,
    title: 'N',
    position: 0,
    created: '2026-12-12T00:00:00Z',
    modified: '2026-12-12T00:00:00Z',
    tags: [],
    trashed: false,
    favourite: false,
    pushed: true,
    note_kind: 'freeform',
    ...(newer ? { newer_version: true } : {})
  };
}

describe('NoteKindRenderer', () => {
  it('opens a note of a newer version in the Markdown editor, and again when a sync changes that', () => {
    tree.notesById = { n1: summary(true) };
    render(NoteKindRenderer, { noteId: 'n1', noteKind: 'freeform' });
    expect(loadNoteKindComponent).toHaveBeenLastCalledWith('markdown');

    tree.notesById = { n1: summary(false) };
    flushSync();
    expect(loadNoteKindComponent).toHaveBeenLastCalledWith('freeform');
  });

  it('takes the version a caller loaded until the tree has the note', () => {
    render(NoteKindRenderer, {
      noteId: 'n1',
      noteKind: 'freeform',
      newerVersion: true
    });
    expect(loadNoteKindComponent).toHaveBeenLastCalledWith('markdown');

    // A later pull brought a revision this app can write.
    tree.notesById = { n1: summary(false) };
    flushSync();
    expect(loadNoteKindComponent).toHaveBeenLastCalledWith('freeform');
  });

  it('opens a Folio note a caller loaded in Folio before the tree has it', () => {
    render(NoteKindRenderer, {
      noteId: 'n1',
      noteKind: 'markdown',
      folio: true
    });
    expect(loadNoteKindComponent).toHaveBeenLastCalledWith(FOLIO_EDITOR);
  });

  it('keeps a markdown editor mounted when the plugin registry refreshes', () => {
    registerPlugin(kindManifest());
    render(NoteKindRenderer, { noteId: 'n1', noteKind: 'markdown' });
    expect(loadNoteKindComponent).toHaveBeenCalledTimes(1);

    // A device-settings refresh re-registers every plugin unchanged.
    registerPlugin(kindManifest());
    registerPlugin(kindManifest('1.0.1'));
    setPluginEnabled('com.example.kinds', false);
    flushSync();

    expect(loadNoteKindComponent).toHaveBeenCalledTimes(1);
  });

  it('keeps a plugin editor mounted when its owner re-registers unchanged', () => {
    registerPlugin(kindManifest());
    render(NoteKindRenderer, { noteId: 'n1', noteKind: PLUGIN_KIND });
    expect(loadNoteKindComponent).toHaveBeenCalledTimes(1);

    registerPlugin(kindManifest());
    flushSync();

    expect(loadNoteKindComponent).toHaveBeenCalledTimes(1);
  });

  it('reloads a plugin note when its owner appears, changes or goes away', () => {
    render(NoteKindRenderer, { noteId: 'n1', noteKind: PLUGIN_KIND });
    expect(loadNoteKindComponent).toHaveBeenCalledTimes(1);

    registerPlugin(kindManifest());
    flushSync();
    expect(loadNoteKindComponent).toHaveBeenCalledTimes(2);

    registerPlugin(kindManifest('1.0.1'));
    flushSync();
    expect(loadNoteKindComponent).toHaveBeenCalledTimes(3);

    setPluginEnabled('com.example.kinds', false);
    flushSync();
    expect(loadNoteKindComponent).toHaveBeenCalledTimes(4);
  });
});
