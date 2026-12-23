/**
 * The browser's own spellchecker, for web builds.
 *
 * Native builds check spelling with the app's dictionaries and keep the
 * webview's checker off (see `crepe-setup.ts`). A web build has no
 * dictionaries, so it hands prose to the browser instead, which also lets a
 * checker extension such as LanguageTool attach to the editor.
 *
 * The browser checks everything under `spellcheck="true"` unless a descendant
 * says otherwise, so the marks the app's own checker skips render with
 * `spellcheck="false"`. So do hashtags and plain @names, which are only text
 * here, so they are found by pattern. Code blocks need nothing here: CodeMirror turns
 * spellcheck off on its own content.
 */

import { Plugin, PluginKey } from '@milkdown/kit/prose/state';
import { DOMSerializer } from '@milkdown/kit/prose/model';
import type { Mark, Node as ProseNode } from '@milkdown/kit/prose/model';
import type { Transaction } from '@milkdown/kit/prose/state';
import { Decoration, DecorationSet } from '@milkdown/kit/prose/view';
import type { MarkViewConstructor } from '@milkdown/kit/prose/view';
import { tagAndNameRanges } from '$lib/diagnostics/ignore-ranges';
import { blockText, isNonProseMark } from './diagnostics';

const browserSpellcheckKey = new PluginKey<DecorationSet>('browserSpellcheck');

export interface BrowserSpellcheckOptions {
  /** Read on every view update, so the setting reaches notes already open. */
  enabled(): boolean;
  /** Calls back when `enabled` may have changed; returns an unsubscribe. */
  subscribe?(changed: () => void): () => void;
}

/**
 * Renders a mark the way ProseMirror does without a mark view, adding
 * `spellcheck="false"` when its text is not prose.
 */
const markView: MarkViewConstructor = (mark: Mark, _view, inline) => {
  const { dom, contentDOM } = DOMSerializer.renderSpec(
    document,
    mark.type.spec.toDOM!(mark, inline)
  );
  if (isNonProseMark(mark) && dom instanceof HTMLElement) {
    dom.setAttribute('spellcheck', 'false');
  }
  return { dom, contentDOM: contentDOM ?? dom };
};

function tagsAndNames(block: ProseNode, pos: number): Decoration[] {
  if (block.type.spec.code) return [];
  return tagAndNameRanges(blockText(block)).map((r) =>
    Decoration.inline(pos + 1 + r.from, pos + 1 + r.to, { spellcheck: 'false' })
  );
}

/** Carries the decorations over an edit, reading only the blocks it touched. */
function afterEdit(value: DecorationSet, tr: Transaction): DecorationSet {
  const blocks = new Map<number, ProseNode>();
  tr.mapping.maps.forEach((map, i) => {
    const later = tr.mapping.slice(i + 1);
    map.forEach((_oldFrom, _oldTo, from, to) => {
      tr.doc.nodesBetween(
        later.map(from, -1),
        later.map(to, 1),
        (node, pos) => {
          if (!node.isTextblock) return true;
          blocks.set(pos, node);
          return false;
        }
      );
    });
  });
  let next = value.map(tr.mapping, tr.doc);
  for (const [pos, block] of blocks) {
    next = next
      .remove(next.find(pos, pos + block.nodeSize))
      .add(tr.doc, tagsAndNames(block, pos));
  }
  return next;
}

export function browserSpellcheckPlugin(
  options: BrowserSpellcheckOptions
): Plugin<DecorationSet> {
  return new Plugin<DecorationSet>({
    key: browserSpellcheckKey,
    state: {
      init: (_config, { doc }) => {
        const found: Decoration[] = [];
        doc.descendants((node, pos) => {
          if (!node.isTextblock) return true;
          found.push(...tagsAndNames(node, pos));
          return false;
        });
        return DecorationSet.create(doc, found);
      },
      apply: (tr, value) => (tr.docChanged ? afterEdit(value, tr) : value)
    },
    props: {
      decorations: (state) => browserSpellcheckKey.getState(state),
      // `autocorrect` is only switched off with spellcheck: it is the
      // keyboard's correction, which a user who wants spelling help keeps.
      attributes: (): Record<string, string> =>
        options.enabled()
          ? { spellcheck: 'true' }
          : { spellcheck: 'false', autocorrect: 'off' },
      markViews: { inlineCode: markView, code: markView, link: markView }
    },
    view(view) {
      // ProseMirror recomputes `attributes` only on a state update.
      const unsubscribe = options.subscribe?.(() =>
        view.dispatch(view.state.tr.setMeta(browserSpellcheckKey, true))
      );
      return { destroy: () => unsubscribe?.() };
    }
  });
}
