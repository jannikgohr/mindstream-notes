import { afterEach, describe, expect, it, vi } from 'vitest';
import { collabServiceCtx } from '@milkdown/plugin-collab';
import * as Y from 'yjs';
import { undoDepth } from '@codemirror/commands';
import { EditorView as CodeMirror } from '@codemirror/view';
import { TextSelection } from '@milkdown/kit/prose/state';
import { endUndo } from './prosemirror-undo-snapshot';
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
    ['Latin', 'z'],
    ['Cyrillic', 'я']
  ])('undoes no more than its own history with %s keys', async (_, key) => {
    crepe = build({});
    await crepe.create();
    const note = new Y.Doc();
    crepe.editor.action((ctx) =>
      ctx.get(collabServiceCtx).bindDoc(note).connect()
    );
    const view = crepe.editor.action((ctx) => ctx.get(editorViewCtx));
    const press = () =>
      view.someProp('handleKeyDown', (handle) =>
        handle(
          view,
          new KeyboardEvent('keydown', { key, keyCode: 90, ctrlKey: true })
        )
      );
    view.dispatch(view.state.tr.insertText('cat', 1));
    press();
    expect(view.state.doc.textContent).toBe('');

    view.dispatch(view.state.tr.insertText('cat', 1));
    view.dispatch(endUndo(view.state, view.state.tr));
    expect(press()).toBe(true);
    expect(view.state.doc.textContent).toBe('cat');
  });

  it('keeps no undo history of its own in a code block', async () => {
    crepe = build({});
    await crepe.create();
    crepe.editor.action(replaceAll('```\nabc\n```\n'));
    const view = crepe.editor.action((ctx) => ctx.get(editorViewCtx));
    const block = view.nodeDOM(0) as HTMLElement;
    document.body.append(view.dom);
    view.dispatch(
      view.state.tr.setSelection(TextSelection.create(view.state.doc, 4))
    );
    view.focus();
    const code = CodeMirror.findFromDOM(
      block.querySelector<HTMLElement>('.cm-editor')!
    )!;

    const tr = view.state.tr.insertText('REMOTE', 4);
    view.dispatch(tr.setMeta('addToHistory', false));
    expect(code.state.doc.toString()).toBe('abcREMOTE');
    expect(undoDepth(code.state)).toBe(0);
    view.dom.remove();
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
