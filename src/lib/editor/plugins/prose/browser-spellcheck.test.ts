import { afterEach, describe, expect, it } from 'vitest';
import { Schema } from '@milkdown/kit/prose/model';
import { EditorState } from '@milkdown/kit/prose/state';
import { EditorView } from '@milkdown/kit/prose/view';
import { browserSpellcheckPlugin } from './browser-spellcheck';
import { noteHref } from '../wikilink-href';

const schema = new Schema({
  nodes: {
    doc: { content: '(paragraph | code_block)+' },
    paragraph: { content: '(text | hardbreak)*', toDOM: () => ['p', 0] },
    code_block: { content: 'text*', code: true, toDOM: () => ['pre', 0] },
    hardbreak: { group: 'inline', inline: true, toDOM: () => ['br'] },
    text: { group: 'inline' }
  },
  marks: {
    inlineCode: { toDOM: () => ['code', 0] },
    link: {
      attrs: { href: {} },
      toDOM: (mark) => ['a', { href: mark.attrs.href as string }, 0]
    }
  }
});

describe('browserSpellcheckPlugin', () => {
  let view: EditorView | undefined;
  afterEach(() => view?.destroy());

  it('checks prose but not code or note links, and follows the setting', () => {
    let enabled = true;
    let changed!: () => void;
    const link = (href: string) => schema.marks.link.create({ href });
    const doc = schema.node('doc', null, [
      schema.node('paragraph', null, [
        schema.text('see '),
        schema.text('cdoe', [schema.marks.inlineCode.create()]),
        schema.text(' and '),
        schema.text('Nott', [link(noteHref('n1'))]),
        schema.text(' or '),
        schema.text('webb', [link('https://example.com')])
      ])
    ]);
    view = new EditorView(document.createElement('div'), {
      state: EditorState.create({
        doc,
        plugins: [
          browserSpellcheckPlugin({
            enabled: () => enabled,
            subscribe: (listener) => {
              changed = listener;
              return () => {};
            }
          })
        ]
      })
    });

    const skipped = [...view.dom.querySelectorAll('[spellcheck="false"]')];
    expect(skipped.map((el) => el.textContent)).toEqual(['cdoe', 'Nott']);
    expect(view.dom.querySelector('a[href^="https"]')?.textContent).toBe(
      'webb'
    );
    expect(view.dom.getAttribute('spellcheck')).toBe('true');

    enabled = false;
    changed();
    expect(view.dom.getAttribute('spellcheck')).toBe('false');
  });

  it('skips hashtags and names as they are typed, but not other text', () => {
    const paragraph = (text: string) =>
      schema.node('paragraph', null, schema.text(text));
    view = new EditorView(document.createElement('div'), {
      state: EditorState.create({
        doc: schema.node('doc', null, [
          paragraph('#größe (#a/b) for @jörg, C#maj #12 a#b mail@exmple'),
          schema.node('code_block', null, schema.text('#define x')),
          schema.node('paragraph', null, [
            schema.text('ask @ada.'),
            schema.node('hardbreak'),
            schema.text('#line @bo...typoo')
          ]),
          paragraph('last')
        ]),
        plugins: [browserSpellcheckPlugin({ enabled: () => true })]
      })
    });
    const skipped = () =>
      [...view!.dom.querySelectorAll('[spellcheck="false"]')].map(
        (el) => el.textContent
      );
    const rest = ['@ada', '#line', '@bo'];
    expect(skipped()).toEqual(['#größe', '#a/b', '@jörg', ...rest]);

    const end = view.state.doc.content.size - 1;
    view.dispatch(view.state.tr.insertText(' #nw', end));
    expect(skipped()).toEqual(['#größe', '#a/b', '@jörg', ...rest, '#nw']);

    view.dispatch(view.state.tr.delete(1, 2));
    expect(skipped()).toEqual(['#a/b', '@jörg', ...rest, '#nw']);
  });
});
