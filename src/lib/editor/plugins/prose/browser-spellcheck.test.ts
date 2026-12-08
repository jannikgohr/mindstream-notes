import { afterEach, describe, expect, it } from 'vitest';
import { Schema } from '@milkdown/kit/prose/model';
import { EditorState } from '@milkdown/kit/prose/state';
import { EditorView } from '@milkdown/kit/prose/view';
import { browserSpellcheckPlugin } from './browser-spellcheck';
import { noteHref } from '../wikilink-href';

const schema = new Schema({
  nodes: {
    doc: { content: 'paragraph+' },
    paragraph: { content: 'text*', toDOM: () => ['p', 0] },
    text: {}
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
});
