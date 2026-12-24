/**
 * How the addresses in a Markdown note render and what a click on one does.
 *
 * Note links are stored as `[Title](mindstream://note/<id>)`. That
 * `mindstream://` scheme is an internal sentinel, never a real URL —
 * assets are fetched through the platform-rewritten
 * `http://mindstream.localhost/…` form instead (see assets/bridge.ts).
 * If the rendered `<a>` keeps the raw scheme as its href, tapping it on
 * the Android WebView triggers a top-level navigation to an unknown
 * scheme (`ERR_UNKNOWN_URL_SCHEME`) and white-screens the app — and JS
 * `preventDefault` doesn't reliably cancel that native navigation.
 *
 * So override the commonmark link schema's `toDOM` to drop `href` for
 * note links (stashing the original on `data-note-href`, where `parseDOM`
 * finds it when a copied link is pasted) while leaving `mark.attrs` — and
 * therefore markdown serialisation via `toMarkdown` — untouched. Opening
 * still flows through the wikilink decoration's `data-note-id` + click
 * handler, neither of which reads the anchor href.
 *
 * An address that may not be a link (see link-address.ts) renders the same way,
 * so it stays in the note and in a copy and leads nowhere.
 */

import type { Editor } from '@milkdown/kit/core';
import { linkAttr, linkSchema } from '@milkdown/kit/preset/commonmark';
import { Plugin } from '@milkdown/kit/prose/state';
import { $prose } from '@milkdown/kit/utils';
import { followLinks, isLinkAddress } from './link-address';
import { parseNoteHref, parseUserHref } from './plugins';

/** Note links and user mentions both use internal `mindstream://` schemes
 *  that must never render as a navigable href. */
const rendersWithoutHref = (href: unknown) =>
  parseNoteHref(href) !== null ||
  parseUserHref(href) !== null ||
  (typeof href === 'string' && !isLinkAddress(href));

/**
 * Follows the links of a note that is open to read, and the address in the
 * link popover. In a note that is open to edit, a click on a link's text places
 * the caret.
 */
const followNoteLinks = $prose(
  () =>
    new Plugin({
      view(view) {
        // The popover is a sibling of the text.
        const root = view.dom.parentElement ?? view.dom;
        return followLinks(root, (link) => {
          // Milkdown empties the popover's href for all but web and mail links.
          if (link.closest('.milkdown-link-preview')) return link.textContent;
          return view.editable ? null : link.getAttribute('href');
        });
      }
    })
);

/**
 * Register both on a Milkdown editor. Must run before `editor.create()` builds
 * the ProseMirror schema — Crepe's config actions all run at create time, so
 * calling this any time before `crepe.create()` is fine.
 */
export function useNoteLinkRules(editor: Editor): void {
  editor.config((ctx) => {
    const buildLinkSchema = ctx.get(linkSchema.key);
    ctx.set(linkSchema.key, (schemaCtx) => {
      const base = buildLinkSchema(schemaCtx);
      return {
        ...base,
        parseDOM: [
          ...(base.parseDOM ?? []),
          {
            tag: 'a[data-note-href]',
            getAttrs: (dom) => {
              const href = dom.getAttribute('data-note-href');
              return rendersWithoutHref(href)
                ? { href, title: dom.getAttribute('title') }
                : false;
            }
          }
        ],
        toDOM: (mark) => {
          const attrs: Record<string, unknown> = {
            ...schemaCtx.get(linkAttr.key)(mark),
            ...mark.attrs
          };
          if (rendersWithoutHref(attrs.href)) {
            attrs['data-note-href'] = attrs.href;
            delete attrs.href;
          }
          return ['a', attrs, 0];
        }
      };
    });
  });
  editor.use(followNoteLinks);
}
