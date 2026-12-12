/**
 * Callouts through the editor the app builds: parse, decorate, serialize.
 */

import { afterEach, describe, expect, it } from 'vitest';
import { editorViewCtx } from '@milkdown/kit/core';
import { closeHistory, undo } from '@milkdown/kit/prose/history';
import { TextSelection } from '@milkdown/kit/prose/state';
import type { EditorView } from '@milkdown/kit/prose/view';
import { replaceAll } from '@milkdown/kit/utils';
import { toMarkdown } from 'mdast-util-to-markdown';
import { buildCrepe } from '$lib/editor/crepe-setup';
import {
  createMarkdownSearchBridge,
  createUserMentionBridge,
  calloutBlockquoteHandler,
  createWikilinkBridge,
  refreshCallouts
} from '$lib/editor/plugins';

type Crepe = ReturnType<typeof buildCrepe>;
const open: Crepe[] = [];
afterEach(async () => {
  for (const crepe of open.splice(0)) await crepe.destroy();
  document.body.replaceChildren();
});

async function editor(enabled: boolean | (() => boolean), markdown: string) {
  const host = document.createElement('div');
  document.body.append(host);
  const crepe = buildCrepe({
    host,
    mobile: false,
    mathEnabled: false,
    autoPairEnabled: true,
    mermaidEnabled: false,
    calloutsEnabled: typeof enabled === 'function' ? enabled : () => enabled,
    wikilinksEnabled: true,
    wikilinkOpenOnClick: () => true,
    wikilinkBridge: createWikilinkBridge(),
    userMentionsEnabled: true,
    userMentionBridge: createUserMentionBridge(),
    currentUsername: () => 'ada',
    searchBridge: createMarkdownSearchBridge(),
    assetBridge: {
      uploadFile: async () => '',
      resolveUrl: (url) => url,
      invalidate: () => [],
      dispose: () => {}
    }
  });
  await crepe.create();
  open.push(crepe);
  crepe.editor.action(replaceAll(markdown));
  const view = crepe.editor.action((ctx) => ctx.get(editorViewCtx));
  return { crepe, host, view };
}

/** Put the selection on the `n`th match of `text`, or select up to `to`. */
function select(view: EditorView, text: string, to?: string) {
  const at = (needle: string) => {
    let found = -1;
    view.state.doc.descendants((node, pos) => {
      const i = node.isText ? (node.text ?? '').indexOf(needle) : -1;
      if (found < 0 && i >= 0) found = pos + i;
      return found < 0;
    });
    if (found < 0) throw new Error(`no ${needle}`);
    return found;
  };
  const anchor = at(text);
  const head = to === undefined ? anchor : at(to);
  view.dispatch(
    view.state.tr.setSelection(
      TextSelection.create(view.state.doc, anchor, head)
    )
  );
}

const hidden = (host: HTMLElement) =>
  [...host.querySelectorAll('.callout-marker')].map((el) =>
    el.classList.contains('callout-marker-hidden')
  );

const NOTE = '> [!note] Read this\n> body\n';

describe('callouts', () => {
  it('saves the marker unescaped, with or without the plugin', async () => {
    for (const enabled of [true, false]) {
      const { crepe } = await editor(
        enabled,
        `${NOTE}\n> [!WARNING]-\n> careful\n`
      );
      expect(crepe.getMarkdown()).toBe(`${NOTE}\n> [!WARNING]-\n> careful\n\n`);
    }
  });

  it('still escapes brackets that are not a callout marker', async () => {
    const { crepe } = await editor(
      true,
      '> a [!note] later\n\n\\[!note] x\n\n> [!note]\\: x\n'
    );
    expect(crepe.getMarkdown()).toBe(
      '> a \\[!note] later\n\n\\[!note] x\n\n> \\[!note]: x\n\n'
    );
  });

  it('draws a callout with its tone and title', async () => {
    const { host } = await editor(true, `${NOTE}\n> plain quote\n`);
    const [callout, plain] = host.querySelectorAll('blockquote');
    expect(callout.className).toContain('callout');
    expect(callout.dataset.callout).toBe('note');
    expect(callout.dataset.calloutTone).toBe('info');
    expect(callout.querySelector('.callout-marker')?.textContent).toBe(
      '[!note]'
    );
    expect(callout.querySelector('.callout-title')?.textContent).toBe(
      ' Read this'
    );
    expect(
      callout.querySelector('.callout-title + .callout-title-break')
    ).not.toBeNull();
    expect(plain.className).not.toContain('callout');
  });

  it('shows the type as the title when none is given', async () => {
    const { host } = await editor(true, '> [!Bug]\n> it broke\n');
    const callout = host.querySelector('blockquote')!;
    expect(callout.dataset.calloutTone).toBe('destructive');
    expect(callout.querySelector('.callout-default-title')?.textContent).toBe(
      'Bug'
    );
  });

  it('saves a quote that starts with formatting, a link, a list or a table', async () => {
    const markdown = [
      '> **Note:** read this',
      '',
      '> [a link](https://example.com) here',
      '',
      '> - one',
      '> - two',
      '',
      '> | a | b |',
      '> | - | - |',
      '> | 1 | 2 |',
      ''
    ].join('\n');
    const { crepe } = await editor(true, markdown);
    expect(crepe.getMarkdown()).toBe(`${markdown}\n`);
  });

  it('leaves a marker in inline code or run into formatting alone', async () => {
    const { crepe, host } = await editor(
      true,
      '> `[!note]` literal\n\n> [!note]**bold**\n'
    );
    expect(host.querySelector('.callout')).toBeNull();
    expect(crepe.getMarkdown()).toBe(
      '> `[!note]` literal\n\n> \\[!note]**bold**\n\n'
    );
  });

  it('escapes a marker followed by an inline node that holds a newline', () => {
    // Inline math, which KaTeX cannot render under happy-dom.
    const tree = {
      type: 'root',
      children: [
        {
          type: 'blockquote',
          children: [
            {
              type: 'paragraph',
              children: [
                { type: 'text', value: '[!note]' },
                { type: 'inlineMath', value: '\nx' }
              ]
            }
          ]
        }
      ]
    };
    const markdown = toMarkdown(tree as never, {
      handlers: {
        blockquote: calloutBlockquoteHandler,
        inlineMath: (node: { value: string }) => `$${node.value}$`
      } as never
    });
    expect(markdown.startsWith('> \\[!note]')).toBe(true);
  });

  it('draws callouts once the plugin turns on after the note opened', async () => {
    let on = false;
    const { crepe, host } = await editor(() => on, NOTE);
    expect(host.querySelector('.callout')).toBeNull();
    on = true;
    crepe.editor.action((ctx) => refreshCallouts(ctx.get(editorViewCtx)));
    expect(host.querySelector('.callout')).not.toBeNull();
  });

  it('shows an icon in place of the marker while the cursor is elsewhere', async () => {
    const { host, view } = await editor(true, `para\n\n${NOTE}`);
    select(view, 'para');
    const icon = host.querySelector('blockquote .callout-icon') as HTMLElement;
    expect(icon.dataset.icon).toBe('pencil');
    expect(icon.querySelector('svg')).not.toBeNull();
    expect(hidden(host)).toEqual([true]);
  });

  it('shows the marker again while the cursor or selection touches the header', async () => {
    const { host, view } = await editor(true, `para\n\n${NOTE}`);
    select(view, 'Read');
    expect(hidden(host)).toEqual([false]);
    expect(host.querySelector('.callout-icon')).not.toBeNull();
    select(view, 'body');
    expect(hidden(host)).toEqual([true]);
    select(view, 'ara', 'ody');
    expect(hidden(host)).toEqual([false]);
  });

  it('puts the cursor on the type when the icon is pressed', async () => {
    const { host, view } = await editor(true, `para\n\n${NOTE}`);
    select(view, 'para');
    const icon = host.querySelector('.callout-icon')!;
    icon.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));
    const { from, to } = view.state.selection;
    expect(view.state.doc.textBetween(from - 6, to + 1)).toBe('[!note]');
    expect(from).toBe(to);
    expect(hidden(host)).toEqual([false]);
  });

  it('leaves shift and right presses on the icon to the editor', async () => {
    const { host, view } = await editor(true, `para\n\n${NOTE}`);
    select(view, 'para');
    const before = view.state.selection;
    const icon = host.querySelector('.callout-icon')!;
    for (const init of [{ shiftKey: true }, { button: 2 }]) {
      const event = new MouseEvent('mousedown', {
        bubbles: true,
        cancelable: true,
        ...init
      });
      icon.dispatchEvent(event);
      expect(event.defaultPrevented).toBe(false);
      expect(view.state.selection.eq(before)).toBe(true);
    }
  });

  it('gives every common type and alias its icon, and unknown types none', async () => {
    const icons: Record<string, string> = {
      note: 'pencil',
      abstract: 'clipboard-list',
      summary: 'clipboard-list',
      TLDR: 'clipboard-list',
      info: 'info',
      todo: 'circle-check',
      tip: 'flame',
      hint: 'flame',
      important: 'flame',
      success: 'check',
      check: 'check',
      done: 'check',
      question: 'circle-question-mark',
      help: 'circle-question-mark',
      faq: 'circle-question-mark',
      warning: 'triangle-alert',
      caution: 'triangle-alert',
      attention: 'triangle-alert',
      failure: 'x',
      fail: 'x',
      missing: 'x',
      danger: 'zap',
      error: 'zap',
      bug: 'bug',
      example: 'list',
      quote: 'quote',
      cite: 'quote'
    };
    const types = [...Object.keys(icons), 'custom'];
    const { host } = await editor(
      true,
      `para\n\n${types.map((t) => `> [!${t}]+ x\n`).join('\n')}`
    );
    const quotes = [...host.querySelectorAll('blockquote')];
    expect(
      quotes.map(
        (q) => (q.querySelector('.callout-icon') as HTMLElement)?.dataset.icon
      )
    ).toEqual([...Object.values(icons), undefined]);
    expect(hidden(host)).toEqual([...types.map((t) => t !== 'custom')]);
  });

  it('undoes an edit to the header without losing the marker', async () => {
    const { crepe, host, view } = await editor(true, `para\n\n${NOTE}`);
    select(view, 'Read');
    view.dispatch(closeHistory(view.state.tr).insertText('Do '));
    select(view, 'body');
    expect(hidden(host)).toEqual([true]);
    undo(view.state, view.dispatch);
    expect(crepe.getMarkdown()).toBe(`para\n\n${NOTE}\n`);
    // Undo puts the cursor back in the header, where the edit was.
    expect(hidden(host)).toEqual([false]);
    select(view, 'body');
    expect(hidden(host)).toEqual([true]);
  });

  it('puts a space before text typed right after a marker with no title, but not before a fold sign', async () => {
    const type = (view: EditorView, text: string) => {
      const { from, to } = view.state.selection;
      const handled = view.someProp('handleTextInput', (f) =>
        f(view, from, to, text, () => view.state.tr.insertText(text, from, to))
      );
      if (!handled) view.dispatch(view.state.tr.insertText(text, from, to));
    };
    const { crepe, view } = await editor(true, '> [!tip]\n> body\n');
    select(view, ']');
    const at = view.state.selection.from + 1;
    view.dispatch(
      view.state.tr.setSelection(TextSelection.create(view.state.doc, at))
    );
    type(view, '-');
    type(view, 'N');
    expect(crepe.getMarkdown()).toBe('> [!tip]- N\n> body\n\n');
  });

  it('leaves blockquotes plain when the plugin is off', async () => {
    const { host } = await editor(false, NOTE);
    expect(host.querySelector('.callout')).toBeNull();
    expect(host.querySelector('.callout-icon')).toBeNull();
  });

  it('drops icons and hidden markers as soon as the plugin turns off', async () => {
    let on = true;
    const { crepe, host, view } = await editor(() => on, `para\n\n${NOTE}`);
    select(view, 'para');
    expect(hidden(host)).toEqual([true]);
    on = false;
    crepe.editor.action((ctx) => refreshCallouts(ctx.get(editorViewCtx)));
    expect(host.querySelector('.callout-icon, .callout-marker')).toBeNull();
    expect(host.querySelector('blockquote')?.textContent).toContain('[!note]');
  });
});
