/**
 * Callouts through the editor the app builds: parse, decorate, serialize.
 */

import { afterEach, describe, expect, it } from 'vitest';
import { editorViewCtx } from '@milkdown/kit/core';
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
  return { crepe, host };
}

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

  it('leaves blockquotes plain when the plugin is off', async () => {
    const { host } = await editor(false, NOTE);
    expect(host.querySelector('.callout')).toBeNull();
  });
});
