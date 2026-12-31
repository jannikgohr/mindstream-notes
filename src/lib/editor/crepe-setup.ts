/**
 * Single place that decides what a fresh Crepe editor looks like for a
 * note in this app. The NoteEditor component only deals with mount /
 * teardown / save lifecycle — every "what features are on, what plugins
 * load, how images persist" decision lives here so adding a new toggle
 * is a one-file change.
 *
 * Why a factory and not a const config:
 *   - The image-block hooks close over a per-note `AssetBridge`
 *     (uploads carry the right `owning_note_id`), so the config is
 *     unique per editor instance.
 *   - The feature flags are read from settings at construct time —
 *     Crepe doesn't let us flip features after `.create()` short of
 *     rebuilding the editor (which would discard live collab state),
 *     so toggles like `editor.math` only apply on the next note open.
 *     Keeping the resolution here means consumers can't drift.
 */

import './crepe-theme.css';
import { Crepe, type CrepeFeature } from '@milkdown/crepe';
import {
  EditorStatus,
  editorViewCtx,
  editorViewOptionsCtx
} from '@milkdown/kit/core';
import type { Ctx } from '@milkdown/kit/ctx';
import { createFloatingPortal } from './floating-portal';
import { remarkStringifyOptionsCtx } from '@milkdown/kit/core';
import { remarkPreserveEmptyLinePlugin } from '@milkdown/kit/preset/commonmark';
import { EditorState, Transaction } from '@codemirror/state';
import { collab } from '@milkdown/plugin-collab';
// Imported via the kit subpath rather than `@milkdown/plugin-listener`
// directly — keeps us from declaring a transitive dep that's already
// bundled through @milkdown/kit.
import { listener } from '@milkdown/kit/plugin/listener';
import { codeBlockConfig } from '@milkdown/kit/component/code-block';
import { uploadConfig } from '@milkdown/kit/plugin/upload';
import type { AssetBridge } from '$lib/assets/bridge';
import { isImageFile, normalizeImageFile } from '$lib/file-drop';
import { tUi } from '$lib/settings/i18n.svelte';
import { $prose } from '@milkdown/kit/utils';
import { Plugin } from '@milkdown/kit/prose/state';
import {
  addCodeBlockMenuItem,
  addMermaidMenuItem,
  autoPair,
  browserSpellcheckPlugin,
  calloutBlockquoteHandler,
  callouts,
  diagnosticsPlugin,
  dispatchReselectOncePerFrame,
  emptyTaskListItems,
  installBlockHandleGuard,
  installSelectionToolbarAutoHide,
  isEmptyParagraph,
  markdownSearchPlugins,
  mermaidLanguageDescription,
  PLAIN_TEXT_LANG,
  plainTextBlocks,
  plainTextIcon,
  plainTextLanguageDescription,
  preserveBlankLines,
  renderMermaidPreview,
  stripPastedInterBlockWhitespace,
  taskListItemHandler,
  userMentionPlugins,
  wikilinkPlugins,
  type MarkdownSearchBridge,
  type SlashMenuBuilder,
  type ProseDiagnosticsOptions,
  type UserMentionBridge,
  type WikilinkBridge
} from './plugins';
import { onlyOwnUndo, undoEndsAtRemoteEdit } from './prosemirror-undo-snapshot';
import { crepeLabels } from './crepe-labels';
import { mobileToolbarRoom } from './mobile-toolbar-room';
import { useNoteLinkRules } from './note-link-schema';

/** `px` on every side. The toolbar comes and goes while the editor stays. */
const aboveToolbar = (px: number) => ({
  top: px,
  right: px,
  left: px,
  get bottom() {
    return px + mobileToolbarRoom();
  }
});

export interface CrepeSetupOptions {
  /** Mount point; Crepe owns the DOM under it. */
  host: HTMLElement;
  /**
   * Mobile gets a different feature set:
   *   - BlockEdit is off (block-handle is a hover affordance + the slash
   *     menu is awkward on a soft keyboard).
   *   - Toolbar is off. Selecting text on a touch device should surface
   *     the webview's own cut/copy/paste menu; Crepe's floating toolbar
   *     covers the selection and pre-empts it. Formatting is not lost —
   *     `MobileEditorToolbar` already sits above the keyboard with the
   *     same commands.
   * The host should also carry the `.mobile-editor` CSS class so the 90px
   * ProseMirror side padding (left intentionally for the desktop block
   * handle) gets zeroed.
   */
  mobile: boolean;
  /** Bundles the KaTeX node + tooltip. Off → math syntax shows raw. */
  mathEnabled: boolean;
  /**
   * Whether spellchecking is currently on. A PREDICATE, not a boolean:
   * Crepe cannot add or remove a plugin after `create()`, so the plugin is
   * always registered and asks per check. Gating registration here meant
   * the setting only reached notes opened afterwards.
   */
  diagnosticsEnabled?: () => boolean;
  /** Lets the plugin re-check when languages or dictionaries change. */
  subscribeDiagnosticsInvalidated?: ProseDiagnosticsOptions['subscribeInvalidate'];
  /** Runs the check; see $lib/diagnostics/editor-diagnostics. */
  diagnosticsCheck?: ProseDiagnosticsOptions['check'];
  /**
   * Web builds: the browser's own spellchecker checks prose while
   * `diagnosticsEnabled` is true. Native builds leave it off and keep the
   * webview's checker silent. With it on, `diagnosticsCheck` never runs.
   */
  browserSpellcheck?: boolean;
  /** Opens the suggestion popover for a right-clicked diagnostic. */
  onDiagnosticMenu?: ProseDiagnosticsOptions['onRequestMenu'];
  /** Closes it again when the document changes underneath. */
  onDiagnosticMenuDismiss?: ProseDiagnosticsOptions['onDismissMenu'];
  /**
   * Draw `> [!type]` blockquotes as callouts. Switched on by a plugin that
   * contributes the `callouts` Markdown extension. A predicate, because that
   * plugin can register after the note opens; see `refreshCallouts`.
   */
  calloutsEnabled?: () => boolean;
  /** When false, the auto-pair plugin isn't even registered. */
  autoPairEnabled: boolean;
  /**
   * Render ```` ```mermaid ```` fences as SVG diagrams below the code.
   * Implemented via Crepe's CodeMirror `renderPreview` hook (Mermaid
   * isn't a Crepe feature flag — see `plugins/mermaid.ts`). When off
   * we don't register the callback at all so the heavyweight
   * `mermaid` module never loads.
   */
  mermaidEnabled: boolean;
  /**
   * Wikilinks: `[[Note Title]]` autocomplete + click-to-open. When
   * enabled, the caller MUST pass a freshly-created `WikilinkBridge`
   * — it carries the per-editor menu state that the popup component
   * also reads. Without the bridge there's no way for the popup to
   * receive open/close/highlight signals.
   */
  wikilinksEnabled: boolean;
  /** True when plain left-click should follow note links. */
  wikilinkOpenOnClick: () => boolean;
  wikilinkBridge: WikilinkBridge | null;
  /**
   * User mentions: `@username` autocomplete + self-highlighting. When enabled,
   * the caller MUST pass a freshly-created `UserMentionBridge` (per-editor menu
   * state the popup component also reads) and a `currentUsername` getter (whose
   * mention gets the "self" highlight).
   */
  userMentionsEnabled: boolean;
  userMentionBridge: UserMentionBridge | null;
  currentUsername: () => string | null;
  /**
   * Per-editor bridge for in-document find & replace. The host
   * (`NoteEditor`) creates it, drives the shared `FindBar` from its
   * reactive state, and the registered search plugin reports match
   * counts back through it. Always registered — find is core editor
   * behaviour, not a gated feature.
   */
  searchBridge: MarkdownSearchBridge;
  /**
   * Drives Crepe's ImageBlock feature. The bridge persists dropped /
   * pasted images into the encrypted SQLite assets table and resolves
   * `asset:mindstream/<id>` URLs back into blob URLs at render time.
   * One bridge per note so uploads route correctly and the blob-URL
   * cache disposes cleanly on editor unmount.
   */
  assetBridge: AssetBridge;
}

/** The node Crepe's Latex feature adds to the schema, absent when math is off. */
export const MATH_NODE = 'math_inline';

/** Put the hint of an open editor's empty block in the current language. */
export function translatePlaceholder(ctx: Ctx): void {
  // By name: Crepe does not export this config.
  const slice = 'placeholderConfigCtx';
  const config = ctx.get<{ text: string }, typeof slice>(slice);
  const text = tUi('editor.placeholder');
  if (config.text === text) return;
  ctx.set(slice, { ...config, text });
  const view = ctx.get(editorViewCtx);
  view.dispatch(view.state.tr);
}

/**
 * A code block's undo runs on the note's history. The one CodeMirror keeps
 * for itself also records what other devices write into the block.
 */
const noCodeHistory = EditorState.transactionExtender.of(() => ({
  annotations: Transaction.addToHistory.of(false)
}));

/**
 * Build and return a Crepe instance with our standard plugin stack
 * applied. Caller is responsible for awaiting `crepe.create()` and for
 * teardown via `crepe.destroy()`.
 */
export function buildCrepe(opts: CrepeSetupOptions): Crepe {
  // Keep the block-handle "+" button from firing on a pointerup whose
  // gesture started elsewhere (e.g. releasing a text-selection drag
  // over the hover handle). Document-level and idempotent, so multiple
  // editors share one guard.
  installBlockHandleGuard(opts.host.ownerDocument);

  // Hide the selection toolbar during selection drags and on outside presses.
  const destroySelectionToolbarGuard = installSelectionToolbarAutoHide(
    opts.host
  );

  const features: Partial<Record<CrepeFeature, boolean>> = {};
  if (opts.mobile) {
    features[Crepe.Feature.BlockEdit] = false;
    features[Crepe.Feature.Toolbar] = false;
  }
  if (!opts.mathEnabled) features[Crepe.Feature.Latex] = false;

  const labels = crepeLabels();
  const imageBlockConfig = {
    ...labels[Crepe.Feature.ImageBlock],
    onUpload: opts.assetBridge.uploadFile,
    // Crepe exposes separate hooks for inline vs block image — both
    // route through the same upload path so the `asset:` URL ends up
    // in the markdown either way.
    inlineOnUpload: opts.assetBridge.uploadFile,
    blockOnUpload: opts.assetBridge.uploadFile,
    proxyDomURL: opts.assetBridge.resolveUrl
  };

  // BlockEdit hosts the "/" slash menu; it is off on mobile, so all of
  // its configuration is desktop-only.
  //
  //   slashMenu.root — takes the menu out of the scrolling pane, where an
  //     absolutely positioned box of its size adds its own height to how
  //     far the note can scroll (see floating-portal.ts).
  //   buildMenu — extends the Advanced group with "Plain text" and "Mermaid
  //     diagram", so nobody has to know their language strings.
  const plainTextLabel = tUi('editor.menu.plainText');
  const slashPortal = opts.mobile ? null : createFloatingPortal(opts.host);
  const blockEditConfig = slashPortal
    ? {
        [Crepe.Feature.BlockEdit]: {
          ...labels[Crepe.Feature.BlockEdit],
          slashMenu: { root: slashPortal.root },
          buildMenu: (builder: SlashMenuBuilder) => {
            addCodeBlockMenuItem(builder, {
              key: 'plain-text',
              label: plainTextLabel,
              icon: plainTextIcon,
              language: PLAIN_TEXT_LANG
            });
            if (opts.mermaidEnabled) {
              addMermaidMenuItem(builder, tUi('editor.menu.mermaid'));
            }
          }
        }
      }
    : {};

  const crepe = new Crepe({
    root: opts.host,
    defaultValue: '',
    features: Object.keys(features).length > 0 ? features : undefined,
    featureConfigs: {
      ...labels,
      [Crepe.Feature.Placeholder]: { text: tUi('editor.placeholder') },
      [Crepe.Feature.ImageBlock]: imageBlockConfig,
      ...blockEditConfig,
      [Crepe.Feature.CodeMirror]: {
        ...labels[Crepe.Feature.CodeMirror],
        extensions: [noCodeHistory],
        ...(opts.mermaidEnabled ? { renderPreview: renderMermaidPreview } : {}),
        renderLanguage: (language) =>
          language === PLAIN_TEXT_LANG ? plainTextLabel : language
      }
    }
  });

  // The portal outlives `crepe.destroy()` (Crepe only removes its own menu
  // element), so tie it to the editor's lifecycle here rather than making
  // every caller thread a teardown handle.
  crepe.editor.onStatusChange((status) => {
    if (status === EditorStatus.Destroyed) {
      slashPortal?.destroy();
      destroySelectionToolbarGuard();
    }
  });

  // Note-link anchors must not carry a navigable `mindstream://` href, or
  // tapping one white-screens the Android WebView — see the helper for the
  // full rationale. Registered before create() builds the schema.
  useNoteLinkRules(crepe.editor);

  // Serializer style. `getMarkdown()` output feeds the raw Source editor, the
  // saved note body, history diffs and exports, so a clean, conventional and
  // STABLE style matters everywhere. Milkdown's defaults are inconsistent
  // (`*` bullets, tab-indented list continuation) and, worse, it serializes
  // bullet lists LOOSE — a blank line between every item — while ordered lists
  // come out tight. We pin a tidy CommonMark style and force tight lists.
  //
  // `ctx.update` spreads the previous value so Milkdown's internal `handlers` /
  // `encode` entries are preserved.
  crepe.editor.config((ctx) => {
    ctx.update(editorViewOptionsCtx, (prev) => ({
      ...prev,
      dispatchTransaction: dispatchReselectOncePerFrame(),
      // ProseMirror's own values, plus what the phone's toolbar covers.
      scrollThreshold: aboveToolbar(0),
      scrollMargin: aboveToolbar(5)
    }));

    // The entries of the code block's language picker. Crepe's own `languages`
    // option is merged over its list by index, so it would replace C and C++.
    ctx.update(codeBlockConfig.key, (prev) => ({
      ...prev,
      languages: [
        plainTextLanguageDescription(plainTextLabel),
        ...(opts.mermaidEnabled ? [mermaidLanguageDescription] : []),
        ...prev.languages
      ]
    }));

    // Crepe only checks `file.type`, but native desktop drags can leave it
    // blank. Use the same extension fallback as the window drop router and
    // normalise the file before storing it so the asset keeps its MIME type.
    ctx.update(uploadConfig.key, (prev) => ({
      ...prev,
      uploader: async (files, schema) => {
        const nodeType = schema.nodes['image-block'] ?? schema.nodes.image;
        if (!nodeType) return [];

        const images = Array.from(files).filter(isImageFile);
        return Promise.all(
          images.map(async (file) => {
            const src = await opts.assetBridge.uploadFile(
              normalizeImageFile(file)
            );
            return nodeType.createAndFill({ src })!;
          })
        );
      }
    }));

    ctx.update(remarkStringifyOptionsCtx, (prev) => ({
      ...prev,
      bullet: '-' as const,
      bulletOrdered: '.' as const,
      listItemIndent: 'one' as const,
      fences: true,
      rule: '-' as const,
      ruleRepetition: 3,
      ruleSpaces: false,
      incrementListMarker: true,
      // Empty task items ("- [ ]") lose their checkbox under the stock gfm
      // handler; see `taskListItemHandler`. `handlers` is applied after the
      // extensions', so this override wins.
      // `blockquote` keeps a callout's `[!type]` unescaped whether or not the
      // Callouts plugin draws it; see `calloutBlockquoteHandler`.
      handlers: {
        ...prev.handlers,
        listItem: taskListItemHandler,
        blockquote: calloutBlockquoteHandler
      },
      // `join` decides how many blank lines go between two siblings (a return
      // of n emits n blank lines; `undefined` = no opinion, use the default 1).
      join: [
        (left: unknown, _right: unknown, parent: { type?: string }) => {
          // Tight lists: 0 blank lines between a list's items, regardless of
          // the mdast `spread` flag Crepe sets. Only sibling *items* are
          // affected; blocks nested inside an item (parent `listItem`) fall
          // through to the default, so a multi-paragraph item still breaks.
          if (parent?.type === 'list') return 0;
          // Empty paragraphs are how we carry blank lines (see
          // plugins/blank-lines.ts). Each one already renders as an empty
          // string, so the default separator around it would double-count:
          // suppressing the blank line AFTER one makes k empty paragraphs emit
          // exactly k + 1 blank lines — the inverse of the parse plugin.
          if (isEmptyParagraph(left)) return 0;
          return undefined;
        }
      ]
    }));
  });

  // Drop Milkdown's "preserve empty line" plugin.
  //
  // It round-trips an EMPTY PARAGRAPH through markdown by serializing it to a
  // literal `<br />` (preset-commonmark serializes `content.size === 0` →
  // `state.addNode('html', …, '<br />')`) and stripping that html node back out
  // on parse. That hack is invisible while WYSIWYG is the only surface, but it
  // leaks badly now that the raw markdown is editable:
  //
  //   - pressing Enter a few times in WYSIWYG litters the Source pane with
  //     `<br />` noise that isn't really markdown, and
  //   - deleting it in Source doesn't stick when a peer is in WYSIWYG: their
  //     editor re-creates the empty paragraph, which re-emits `<br />` over
  //     collab, so the line break "comes back" every time it's removed.
  //
  // We replace it with `preserveBlankLines` below, which carries the same
  // information symmetrically in the blank lines themselves (k empty
  // paragraphs <-> k + 1 blank lines) instead of smuggling HTML into the doc.
  // `remove` is async in Milkdown. `buildCrepe` is sync and the editor isn't
  // created until `.create()` runs later, so the removal is queued rather
  // than raced — but mark the discard so it isn't mistaken for a sync call.
  void crepe.editor.remove(remarkPreserveEmptyLinePlugin);
  crepe.editor.use(preserveBlankLines);

  // Recognise a bare `- [ ]` as an empty task item. GFM needs content after the
  // checkbox before it counts as one, which makes every half-typed task in the
  // Source pane render as literal `[ ]` text in WYSIWYG — and the next resync
  // escapes it to `- \[ ]`, so it can never become a task. See the plugin.
  crepe.editor.use(emptyTaskListItems);

  // Pasting something copied out of a ProseMirror editor preserves whitespace
  // verbatim, so newlines between the clipboard HTML's block tags would land as
  // a paragraph of spaces. Unconditional: it's a correctness fix for our own
  // copy/paste, not a feature.
  crepe.editor.use(stripPastedInterBlockWhitespace);

  crepe.editor.use(plainTextBlocks(plainTextLabel));

  crepe.editor.use($prose(undoEndsAtRemoteEdit));
  crepe.editor.use($prose(onlyOwnUndo));
  crepe.editor.use(collab);

  // In-document find & replace. Registered unconditionally — it only does
  // work once the host feeds it a query via the bridge — and before the
  // listener so its decorations are in place for the first paint.
  for (const p of markdownSearchPlugins(opts.searchBridge)) {
    crepe.editor.use(p);
  }

  // The listener plugin gives EditorToolbar a single hook to refresh
  // its mark-active state (Bold/Italic icons) on every transaction —
  // selectionUpdated and updated cover cursor moves, typing, remote
  // collab edits, etc. Without it the toolbar would have to install
  // its own prose plugin, which Crepe doesn't allow post-create.
  crepe.editor.use(listener);

  // Local plugins from $lib/editor/plugins, each gated by its own
  // setting. Skipped entirely (not just no-op'd) when off so we don't
  // run their handlers on every keystroke.
  //
  // Order between these two doesn't matter: wikilink detects opens in
  // `apply()` based on cursor position rather than intercepting input,
  // so auto-pair's handleTextInput return-true doesn't shadow it.
  if (opts.wikilinksEnabled && opts.wikilinkBridge) {
    // wikilinkPlugins returns [trigger, decoration] — the trigger
    // owns the menu open/close state and key handling; the decoration
    // runs independently to style existing links as clickable.
    for (const p of wikilinkPlugins(opts.wikilinkBridge, {
      openOnClick: opts.wikilinkOpenOnClick
    })) {
      crepe.editor.use(p);
    }
  }
  // User mentions — same pattern as wikilinks: a trigger plugin owns the menu,
  // the decoration plugin styles committed mentions (and the "self" one).
  if (opts.userMentionsEnabled && opts.userMentionBridge) {
    for (const p of userMentionPlugins(opts.userMentionBridge, {
      currentUsername: opts.currentUsername
    })) {
      crepe.editor.use(p);
    }
  }
  // Before auto-pair: callouts put a space ahead of a title's first character.
  if (opts.calloutsEnabled) crepe.editor.use(callouts(opts.calloutsEnabled));
  if (opts.autoPairEnabled) crepe.editor.use(autoPair);

  // Diagnostics last: it only decorates and never handles input, so it
  // cannot shadow the plugins above. Registered whatever the setting says; see
  // `diagnosticsEnabled` above for why it is a predicate.
  if (opts.diagnosticsCheck && !opts.browserSpellcheck) {
    crepe.editor.use(
      $prose(() =>
        diagnosticsPlugin({
          check: opts.diagnosticsCheck!,
          enabled: opts.diagnosticsEnabled,
          subscribeInvalidate: opts.subscribeDiagnosticsInvalidated,
          onRequestMenu: opts.onDiagnosticMenu,
          onDismissMenu: opts.onDiagnosticMenuDismiss
        })
      )
    );
  }

  if (opts.browserSpellcheck) {
    crepe.editor.use(
      $prose(() =>
        browserSpellcheckPlugin({
          enabled: opts.diagnosticsEnabled ?? (() => true),
          subscribe: opts.subscribeDiagnosticsInvalidated
        })
      )
    );
    return crepe;
  }

  // Native builds: turn the webview's own spellchecker off, unconditionally.
  //
  // Two checkers on one document means two sets of red squiggles that
  // disagree, and the native one's suggestions are unreachable in PROD
  // anyway because the root layout suppresses the context menu. This app
  // owns spellchecking: when the setting is off there is none, rather than
  // a silent fallback to a checker the user cannot configure or query.
  //
  // `autocorrect` rides along for Android, where `spellcheck` alone did not
  // stop the squiggles (reported on 0.1.14): on a contenteditable the
  // keyboard keeps underlining regardless. `autocorrect="off"` is the other
  // attribute an IME reads, and it is the only lever the web platform offers
  // here — note it needs a WebView on Chromium 137+ to have any effect, so
  // an old system WebView will still show the native underlines.
  // `autocapitalize` is deliberately left alone: that is ordinary typing
  // help, not a second opinion about spelling.
  crepe.editor.use(
    $prose(
      () =>
        new Plugin({
          props: { attributes: { spellcheck: 'false', autocorrect: 'off' } }
        })
    )
  );

  return crepe;
}
