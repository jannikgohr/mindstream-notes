import { afterEach, describe, expect, it, vi } from 'vitest';
import { mockApi } from '$lib/api/mock-store';
import { toasts } from '$lib/components/toast.svelte';
import {
  ASSET_SCHEME,
  createAssetBridge,
  mapAssetUrlToWebview
} from './bridge';

describe('uploading an image', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    toasts.items = [];
  });

  it('says why one could not be stored, which the editor only logs', async () => {
    const failure = new Error('This file is too large.');
    vi.spyOn(mockApi, 'uploadDrawingAsset').mockRejectedValue(failure);
    const image = new File(['x'], 'photo.png', { type: 'image/png' });
    await expect(createAssetBridge('note').uploadFile(image)).rejects.toBe(
      failure
    );
    expect(toasts.items).toMatchObject([
      { message: expect.stringContaining(failure.message), variant: 'error' }
    ]);
  });
});

describe('mapAssetUrlToWebview', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('names the note whose space the attachment is looked up in', () => {
    vi.stubGlobal('navigator', { userAgent: 'Linux' });
    expect(mapAssetUrlToWebview('note_1', `${ASSET_SCHEME}asset_2`)).toBe(
      'mindstream://localhost/note_1/asset_2'
    );
    vi.stubGlobal('navigator', { userAgent: 'Windows NT 10.0' });
    expect(mapAssetUrlToWebview('note 1', `${ASSET_SCHEME}asset/2`)).toBe(
      'http://mindstream.localhost/note%201/asset%2F2'
    );
  });
});
