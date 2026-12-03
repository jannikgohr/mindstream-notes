import { afterEach, describe, expect, it, vi } from 'vitest';
import { ASSET_SCHEME, mapAssetUrlToWebview } from './bridge';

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
