/**
 * The browser's own spellchecker in the raw-text surface, for web builds.
 * The mirror of `../prose/browser-spellcheck.ts`.
 *
 * The ranges the syntax says are not prose render with `spellcheck="false"`.
 * They are found with every edit and not after a pause: the browser checks a
 * word as it is typed, and its squiggle can outlive a late attribute.
 */

import { ChangeSet, type Extension } from '@codemirror/state';
import {
  Decoration,
  EditorView,
  ViewPlugin,
  type DecorationSet,
  type ViewUpdate
} from '@codemirror/view';
import { mergeRanges, tagAndNameRanges } from '$lib/diagnostics/ignore-ranges';
import type { DiagnosticSyntax } from '$lib/diagnostics/syntax';
import type { TextRange } from '$lib/diagnostics/types';

export interface SourceBrowserSpellcheckOptions {
  syntax: DiagnosticSyntax;
  enabled(): boolean;
  subscribe?(changed: () => void): () => void;
}

const noSpellcheck = Decoration.mark({ attributes: { spellcheck: 'false' } });

const decorate = (ranges: TextRange[]): DecorationSet =>
  Decoration.set(
    ranges
      .filter((r) => r.from < r.to)
      .map((r) => noSpellcheck.range(r.from, r.to))
  );

export function sourceBrowserSpellcheck(
  options: SourceBrowserSpellcheckOptions
): Extension {
  const { syntax, enabled } = options;
  // Elsewhere `#` and `@` are syntax, which the ranges already cover.
  const hasTags = syntax.id === 'plain' || syntax.id === 'markdown';

  const nonProse = ViewPlugin.fromClass(
    class {
      decorations: DecorationSet = Decoration.none;
      /** The edits since the text a syntax in a Worker is reading. */
      private reading: ChangeSet | null = null;
      private destroyed = false;
      private readonly unsubscribe: (() => void) | undefined;

      constructor(private readonly view: EditorView) {
        this.find(view.state.doc.toString());
        this.unsubscribe = options.subscribe?.(() => {
          if (!this.reading) this.find(this.view.state.doc.toString());
          // Decorations and content attributes are only re-read on an update.
          this.view.dispatch({});
        });
      }

      update(update: ViewUpdate) {
        if (!update.docChanged) return;
        this.decorations = this.decorations.map(update.changes);
        if (this.reading) this.reading = this.reading.compose(update.changes);
        else this.find(update.state.doc.toString());
      }

      destroy() {
        this.destroyed = true;
        this.unsubscribe?.();
      }

      private find(text: string) {
        if (!enabled()) return;
        const ranges = syntax.ignoreRanges(text);
        if (Array.isArray(ranges)) {
          this.decorations = decorate(
            hasTags
              ? mergeRanges([...ranges, ...tagAndNameRanges(text)])
              : ranges
          );
        } else void this.take(ranges, text.length);
      }

      private async take(found: Promise<TextRange[]>, length: number) {
        this.reading = ChangeSet.empty(length);
        let ranges: TextRange[] | null = null;
        try {
          ranges = await found;
        } catch (error) {
          console.error('Finding text to leave unchecked failed', error);
        }
        const since = this.reading;
        this.reading = null;
        if (this.destroyed) return;
        if (ranges) {
          this.decorations = decorate(
            ranges.map((r) => ({
              from: since.mapPos(r.from, 1),
              to: since.mapPos(r.to, -1)
            }))
          );
        }
        if (!since.empty) this.find(this.view.state.doc.toString());
        this.view.dispatch({});
      }
    },
    { decorations: (plugin) => plugin.decorations }
  );

  return [
    nonProse,
    EditorView.contentAttributes.of(() =>
      enabled() ? { spellcheck: 'true' } : null
    )
  ];
}
