import { afterEach, describe, expect, it } from 'vitest';
import { editorViewCtx } from '@milkdown/kit/core';
import { buildCrepe } from './crepe-setup';
import {
  createMarkdownSearchBridge,
  createUserMentionBridge,
  createWikilinkBridge
} from './plugins';
import { diagnosticsPluginKey } from './plugins/prose/diagnostics';

describe('buildCrepe', () => {
  let crepe: ReturnType<typeof buildCrepe> | undefined;
  afterEach(() => crepe?.destroy());

  it.each([
    { browserSpellcheck: false, checks: true },
    { browserSpellcheck: true, checks: false }
  ])(
    "runs the app's prose check only without the browser's: $browserSpellcheck",
    async ({ browserSpellcheck, checks }) => {
      crepe = buildCrepe({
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
        diagnosticsCheck: async () => [],
        browserSpellcheck
      });
      await crepe.create();
      const { state } = crepe.editor.action((ctx) => ctx.get(editorViewCtx));
      expect(diagnosticsPluginKey.getState(state) !== undefined).toBe(checks);
    }
  );
});
