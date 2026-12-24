/**
 * Mermaid diagram support for Crepe.
 *
 *   1. `renderMermaidPreview` — passed to Crepe's CodeMirror feature
 *      config as `renderPreview`. For a `mermaid` fence it renders the
 *      diagram below the editable code with Pele (obsidianmd/pele).
 *
 *   2. `addMermaidMenuItem` — adds a "Mermaid diagram" item to the
 *      Advanced group of Crepe's slash menu.
 *
 * Pele's colors are CSS variables (mapped to the app theme in app.css), so
 * diagrams follow theme switches without a re-render. Links and images are
 * off, so a shared note's diagram can't navigate the app or make network
 * requests.
 */

import {
  LanguageDescription,
  LanguageSupport,
  StreamLanguage
} from '@codemirror/language';
import type { Ctx } from '@milkdown/kit/ctx';
import { commandsCtx } from '@milkdown/kit/core';
import {
  addBlockTypeCommand,
  clearTextInCurrentBlockCommand,
  codeBlockSchema
} from '@milkdown/kit/preset/commonmark';
import type { Mounted } from 'pele/lazy';
import { tUi } from '$lib/settings/i18n.svelte';

/** Crepe's picker passes the LanguageDescription's `name` ("Mermaid")
 *  verbatim, so the guard in `renderMermaidPreview` compares
 *  case-insensitively. */
const MERMAID_LANG = 'mermaid';

/** Crepe's renderPreview applyPreview callback. */
type ApplyPreview = (value: null | string | HTMLElement) => void;

let nextPreviewId = 0;
const mounts = new Set<{ el: HTMLElement; mount: Mounted }>();

function applyMermaidError(applyPreview: ApplyPreview, message: string) {
  const errEl = document.createElement('div');
  errEl.className = 'mermaid-preview-error';
  errEl.textContent = message;
  applyPreview(errEl);
}

/**
 * Crepe `renderPreview` hook for Mermaid. Return `null` for any other
 * language so Crepe falls through to its default handling.
 *
 * Crepe doesn't insert the element we return: it sanitizes it to HTML and
 * sets the preview's innerHTML. So we tag the placeholder, find Crepe's
 * copy once it is in the document and mount Pele there. Mounted, Pele
 * reads the editor font, fits the column width by wrapping labels, and
 * lays out again when the column resizes.
 */
export function renderMermaidPreview(
  language: string,
  content: string,
  applyPreview: ApplyPreview
): null | HTMLElement {
  if (language.toLowerCase() !== MERMAID_LANG) return null;
  if (!content.trim()) return null;

  const id = String(++nextPreviewId);
  const placeholder = document.createElement('div');
  placeholder.className = 'mermaid-preview';
  placeholder.dataset.mermaidPreview = id;

  void import('pele/lazy')
    .then(async ({ mountAsync }) => {
      // Crepe inserts its copy when Vue flushes, in a microtask.
      await new Promise(requestAnimationFrame);
      const el = document.querySelector<HTMLElement>(
        `[data-mermaid-preview="${id}"]`
      );
      // Gone: a later edit replaced this preview.
      if (!el) return;
      for (const old of mounts) {
        if (old.el.isConnected) continue;
        old.mount.destroy();
        mounts.delete(old);
      }
      const mount = await mountAsync(el, content, {
        links: false,
        images: false,
        zoom: false
      });
      mounts.add({ el, mount });
    })
    .catch((err) => {
      console.error('[mermaid] dynamic import failed', err);
      applyMermaidError(applyPreview, tUi('editor.mermaid.loadFailed'));
    });

  return placeholder;
}

/* --- Slash-menu integration ------------------------------------------------- */

/**
 * Subset of Crepe's `GroupBuilder` that we actually use. Typed
 * structurally rather than imported so we don't reach into Crepe's
 * private subpaths — the call site in `crepe-setup.ts` passes the
 * fully-typed builder Crepe hands to `buildMenu`, and TS validates the
 * shape against this interface.
 */
interface MenuItemSpec {
  label: string;
  icon: string;
  onRun: (ctx: Ctx) => void;
}
interface MenuGroup {
  addItem(key: string, item: MenuItemSpec): unknown;
}
export interface SlashMenuBuilder {
  getGroup(key: string): MenuGroup;
  addGroup(key: string, label: string): MenuGroup;
}

// Lucide-style "workflow" glyph. Crepe accepts icon strings (innerHTML)
// so SVG markup drops in directly alongside the rest of its menu items.
const mermaidIcon = `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="8" height="8" x="3" y="3" rx="2"/><path d="M7 11v4a2 2 0 0 0 2 2h4"/><rect width="8" height="8" x="13" y="13" rx="2"/></svg>`;

/**
 * Add an item to the Advanced group of Crepe's slash menu that inserts a code
 * block in `language`.
 *
 * Crepe's default config always provides an 'advanced' group (alongside
 * Code, Image, Table, Math), so `getGroup` is the normal path. The
 * fallback `addGroup` is paranoia for the case where a future config
 * sets `advancedGroup: null`.
 */
export function addCodeBlockMenuItem(
  builder: SlashMenuBuilder,
  item: { key: string; label: string; icon: string; language: string }
) {
  let group: MenuGroup;
  try {
    group = builder.getGroup('advanced');
  } catch {
    group = builder.addGroup('advanced', tUi('editor.toolbar.advanced.group'));
  }
  group.addItem(item.key, {
    label: item.label,
    icon: item.icon,
    onRun: (ctx) => {
      const commands = ctx.get(commandsCtx);
      const codeBlock = codeBlockSchema.type(ctx);
      commands.call(clearTextInCurrentBlockCommand.key);
      commands.call(addBlockTypeCommand.key, {
        nodeType: codeBlock,
        attrs: { language: item.language }
      });
    }
  });
}

/** The fence's language is what routes it through `renderMermaidPreview`. */
export const addMermaidMenuItem = (builder: SlashMenuBuilder, label: string) =>
  addCodeBlockMenuItem(builder, {
    key: 'mermaid',
    label,
    icon: mermaidIcon,
    language: MERMAID_LANG
  });

/* --- Code-block language-picker integration -------------------------------- */

/**
 * A no-op CodeMirror language for Mermaid: no syntax highlighting (none
 * exists upstream — see Milkdown discussion #1479), but a real `Language`
 * instance is required because Crepe's LanguageLoader calls `.load()` on
 * the descriptor when the user picks it from the dropdown and crashes if
 * `support` is missing.
 *
 * The token function MUST advance the stream: CodeMirror's readToken
 * throws "Stream parser failed to advance stream." if ten calls in a
 * row leave the position unchanged, and that exception fires on every
 * highlight pass — which broke typing inside mermaid blocks entirely.
 * `skipToEnd()` consumes the whole line as one untagged token: no
 * highlighting (none exists upstream — see Milkdown discussion #1479),
 * but a well-behaved parser. The diagram is rendered below the code
 * via `renderMermaidPreview`, so highlighting the source itself adds
 * nothing anyway.
 *
 * Display name is `Mermaid` (capitalised) so it reads well in the
 * picker; alias `mmd` covers the conventional file extension. The
 * lowercased `mermaid` form is added automatically by LanguageDescription.
 */
const mermaidStreamLanguage = StreamLanguage.define({
  name: MERMAID_LANG,
  token: (stream) => {
    stream.skipToEnd();
    return null;
  }
});

export const mermaidLanguageDescription = LanguageDescription.of({
  name: 'Mermaid',
  alias: ['mmd'],
  extensions: ['mmd'],
  support: new LanguageSupport(mermaidStreamLanguage)
});
