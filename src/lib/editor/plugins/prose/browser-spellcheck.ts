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
 * `spellcheck="false"`. Code blocks need nothing here: CodeMirror turns
 * spellcheck off on its own content.
 */

import { Plugin, PluginKey } from '@milkdown/kit/prose/state';
import { DOMSerializer } from '@milkdown/kit/prose/model';
import type { Mark } from '@milkdown/kit/prose/model';
import type { MarkViewConstructor } from '@milkdown/kit/prose/view';
import { isNonProseMark } from './diagnostics';

const browserSpellcheckKey = new PluginKey('browserSpellcheck');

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

export function browserSpellcheckPlugin(
  options: BrowserSpellcheckOptions
): Plugin {
  return new Plugin({
    key: browserSpellcheckKey,
    props: {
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
