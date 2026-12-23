/**
 * The plain text block: a code block whose language is `plain-text`, drawn as
 * a sticky note. A converted sticky note arrives as one.
 *
 * The document keeps an ordinary code block, so any other editor shows the
 * text as it is. `text` and `plaintext` are left alone: existing code blocks
 * use them.
 */

import {
  LanguageDescription,
  LanguageSupport,
  StreamLanguage
} from '@codemirror/language';
import { EditorView } from '@codemirror/view';
import type { Node as ProseNode } from '@milkdown/kit/prose/model';
import { Plugin, PluginKey } from '@milkdown/kit/prose/state';
import { Decoration, DecorationSet } from '@milkdown/kit/prose/view';
import { $prose } from '@milkdown/kit/utils';

/** Also written by `sticky_note_body` in src-tauri/src/shortcut_actions.rs. */
export const PLAIN_TEXT_LANG = 'plain-text';

// Lucide's "sticky-note" glyph.
export const plainTextIcon = `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M16 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2V8Z"/><path d="M15 3v4a2 2 0 0 0 2 2h4"/></svg>`;

/** The picker entry. `label` makes it findable by its translated name. */
export const plainTextLanguageDescription = (label: string) =>
  LanguageDescription.of({
    name: PLAIN_TEXT_LANG,
    alias: [label],
    support: new LanguageSupport(
      StreamLanguage.define({
        name: PLAIN_TEXT_LANG,
        token: (stream) => {
          stream.skipToEnd();
          return null;
        },
        // Typing a bracket or quote must not add its partner.
        languageData: { closeBrackets: { brackets: [] } }
      }),
      EditorView.lineWrapping
    )
  });

const key = new PluginKey<DecorationSet>('plain-text-block');

/** Marks the blocks for app.css, which also draws `label` in their header. */
export const plainTextBlocks = (label: string) =>
  $prose(() => {
    const attrs = {
      class: 'plain-text-block',
      style: `--plain-text-label: ${JSON.stringify(label)}`
    };
    const build = (doc: ProseNode) => {
      const found: Decoration[] = [];
      doc.descendants((node, pos) => {
        if (
          node.type.name === 'code_block' &&
          node.attrs.language === PLAIN_TEXT_LANG
        ) {
          found.push(Decoration.node(pos, pos + node.nodeSize, attrs));
        }
        return !node.isTextblock;
      });
      return DecorationSet.create(doc, found);
    };
    return new Plugin<DecorationSet>({
      key,
      state: {
        init: (_, state) => build(state.doc),
        apply: (tr, prev) => (tr.docChanged ? build(tr.doc) : prev)
      },
      props: { decorations: (state) => key.getState(state) }
    });
  });
