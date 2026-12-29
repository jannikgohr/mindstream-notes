import { cleanup, render, screen } from '@testing-library/svelte';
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
import PdfDocumentEditor from './PdfDocumentEditor.svelte';

afterEach(cleanup);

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
