import { cleanup, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, expect, it, vi } from 'vitest';

const fetchAssetBytes = vi.hoisted(() => vi.fn());
vi.mock('$lib/api', async (original) => ({
  ...(await original<object>()),
  etebaseSession: async () => null,
  fetchAssetBytes,
  loadNote: async (id: string) => ({
    id,
    body: '{"pdfAssetId":"asset_1"}',
    revision: 1,
    trashed: false,
    yrs_state: []
  })
}));

import { emit, TauriEventName, type TauriEvents } from '$lib/api/events';
import type { Collection, NoteSummary } from '$lib/api';
import { tree } from '$lib/stores/tree.svelte';
import PdfDocumentEditor from './PdfDocumentEditor.svelte';

afterEach(() => {
  cleanup();
  tree.ready = false;
  tree.notesById = {};
  tree.collectionsById = {};
});

const synced = (assets_pulled_ids: string[]) =>
  emit(TauriEventName.SyncCompleted, {
    assets_pulled_ids,
    notes_pulled_ids: []
  } as unknown as TauriEvents['sync-completed']);

it('opens a PDF that was not here once a sync brings it', async () => {
  fetchAssetBytes.mockRejectedValueOnce(new Error('not here yet'));
  render(PdfDocumentEditor, { noteId: 'note' });
  await screen.findByText('not here yet');

  await synced(['asset_2']);
  expect(fetchAssetBytes).toHaveBeenCalledTimes(1);

  const asked = new Promise((resolve) =>
    fetchAssetBytes.mockImplementation((...args) => {
      resolve(args);
      return new Promise(() => {});
    })
  );
  await synced(['asset_1']);
  expect(await asked).toEqual(['note', 'asset_1', 'application/pdf']);
  expect(screen.queryByText('not here yet')).toBeNull();
});

it('takes no marks while the note or a folder above it is in the trash', async () => {
  fetchAssetBytes.mockReturnValue(new Promise(() => {}));
  const show = (trashed: { note?: boolean; folder?: boolean }) => {
    tree.collectionsById = {
      folder: {
        id: 'folder',
        parent_collection_id: null,
        trashed: trashed.folder ?? false
      } as Collection
    };
    tree.notesById = {
      note: {
        id: 'note',
        parent_collection_id: 'folder',
        trashed: trashed.note ?? false
      } as NoteSummary
    };
  };
  tree.ready = true;
  show({});
  render(PdfDocumentEditor, { noteId: 'note' });
  const highlight = () =>
    screen.getByRole<HTMLButtonElement>('button', {
      name: 'Highlight',
      hidden: true
    }).disabled;
  await waitFor(() => expect(fetchAssetBytes).toHaveBeenCalled());
  expect(highlight()).toBe(false);

  show({ folder: true });
  await tick();
  expect(highlight()).toBe(true);
  show({});
  await tick();
  expect(highlight()).toBe(false);
  show({ note: true });
  await tick();
  expect(highlight()).toBe(true);
});
