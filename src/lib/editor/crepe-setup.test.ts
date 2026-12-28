import { afterEach, describe, expect, it, vi } from 'vitest';
import { editorViewCtx } from '@milkdown/kit/core';
import { replaceAll } from '@milkdown/kit/utils';
import { buildCrepe, type CrepeSetupOptions } from './crepe-setup';
import {
  createMarkdownSearchBridge,
  createUserMentionBridge,
  createWikilinkBridge
} from './plugins';
import { diagnosticsPluginKey } from './plugins/prose/diagnostics';

const build = (options: Partial<CrepeSetupOptions>) =>
  buildCrepe({
    host: document.createElement('div'),
    mobile: false,
    mathEnabled: false,
    autoPairEnabled: false,
    mermaidEnabled: false,
    wikilinksEnabled: false,
    wikilinkOpenOnClick: () => true,
    wikilinkBridge: createWikilinkBridge(),
    userMentionsEnabled: false,
    userMentionBridge: createUserMentionBridge(),
    currentUsername: () => null,
    searchBridge: createMarkdownSearchBridge(),
    assetBridge: {
      uploadFile: async () => '',
      resolveUrl: (url) => url,
      invalidate: () => [],
      dispose: () => {}
    },
    ...options
  });

describe('buildCrepe', () => {
  let crepe: ReturnType<typeof buildCrepe> | undefined;
  afterEach(async () => {
    await crepe?.destroy();
    vi.unstubAllGlobals();
  });

  it('updates the editor once for all list items drawn in a frame', async () => {
    crepe = build({});
    await crepe.create();
    let frame: FrameRequestCallback[] = [];
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) =>
      frame.push(callback)
    );
    crepe.editor.action(replaceAll('- item\n'.repeat(30)));
    const view = crepe.editor.action((ctx) => ctx.get(editorViewCtx));
    const update = vi.spyOn(view, 'updateState');
    const drawn = frame;
    frame = [];
    expect(drawn.length).toBeGreaterThanOrEqual(30);
    for (const callback of drawn) callback(0);
    expect(update).toHaveBeenCalledTimes(1);
  });

  it.each([
    { browserSpellcheck: false, checks: true },
    { browserSpellcheck: true, checks: false }
  ])(
    "runs the app's prose check only without the browser's: $browserSpellcheck",
    async ({ browserSpellcheck, checks }) => {
      crepe = build({ diagnosticsCheck: async () => [], browserSpellcheck });
      await crepe.create();
      const { state } = crepe.editor.action((ctx) => ctx.get(editorViewCtx));
      expect(diagnosticsPluginKey.getState(state) !== undefined).toBe(checks);
    }
  );
});
