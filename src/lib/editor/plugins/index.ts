/**
 * Local editor plugins — small, private extensions layered on top of the
 * editors this app ships, adding features they don't come with (or where
 * we want notes-app-specific behaviour).
 *
 * Two editor families use them:
 *
 *   - `prose/`  — Milkdown/ProseMirror plugins for Markdown notes. Each is
 *     a `$prose` (or `$useKeymap`, `$inputRule`, …) factory from
 *     `@milkdown/kit/utils` so it plugs into `crepe.editor.use(...)` like
 *     any other Milkdown plugin.
 *   - `source/` — CodeMirror 6 extensions for the source editor of plugin
 *     note kinds (Typst and the like). Markdown notes have no source view.
 *
 * The wikilink and user-mention bridges at the root carry the
 * autocomplete-menu state the popup components read.
 *
 * Keep the plugins self-contained — no Svelte stores, no app-state
 * imports — so they can be unit-tested against a bare ProseMirror view /
 * CodeMirror state and re-used by the mobile / freeform shells too.
 *
 * Registration happens in `$lib/editor/crepe-setup.ts` (prose) and
 * `$lib/editor/source/SourceEditor.svelte` (source).
 */

/* --- Shared (surface-agnostic) -------------------------------------------- */

export {
  createWikilinkBridge,
  type CaretRect,
  type WikilinkBridge
} from './wikilink-bridge.svelte';
export {
  createUserMentionBridge,
  type MentionUser,
  type UserMentionBridge
} from './user-mention-bridge.svelte';
export { noteHref, parseNoteHref } from './wikilink-href';
export { parseUserHref, userHref } from './user-mention-href';

/* --- WYSIWYG (Milkdown / ProseMirror) ------------------------------------- */

export { autoPair } from './prose/auto-pair';
export {
  calloutBlockquoteHandler,
  callouts,
  refreshCallouts
} from './prose/callouts';
export { isEmptyParagraph, preserveBlankLines } from './prose/blank-lines';
export { installBlockHandleGuard } from './prose/block-handle-guard';
export {
  stripInterBlockWhitespace,
  stripPastedInterBlockWhitespace
} from './prose/paste-whitespace';
export { installSelectionToolbarAutoHide } from './prose/selection-toolbar';
export { dispatchReselectOncePerFrame } from './prose/list-item-reselect';
export { emptyTaskListItems, taskListItemHandler } from './prose/task-list';
export {
  browserSpellcheckPlugin,
  type BrowserSpellcheckOptions
} from './prose/browser-spellcheck';
export {
  analyzeDocument,
  diagnosticDecorations,
  diagnosticsPlugin,
  diagnosticsPluginKey,
  type DocumentAnalysis,
  type ProseDiagnosticsOptions
} from './prose/diagnostics';
export {
  PLAIN_TEXT_LANG,
  plainTextBlocks,
  plainTextIcon,
  plainTextLanguageDescription
} from './prose/plain-text';
export {
  addCodeBlockMenuItem,
  addMermaidMenuItem,
  mermaidLanguageDescription,
  renderMermaidPreview,
  type SlashMenuBuilder
} from './prose/mermaid';
export { refreshWikilinkDecorations, wikilinkPlugins } from './prose/wikilink';
export {
  refreshMentionDecorations,
  userMentionPlugins,
  type UserMentionPluginOptions
} from './prose/user-mention';
export {
  createMarkdownSearchBridge,
  markdownSearchPlugins,
  type MarkdownSearchBridge,
  type MarkdownSearchOptions
} from './prose/markdown-search';

/* --- Source (CodeMirror) --------------------------------------------------- */

export { sourceAutoPair } from './source/auto-pair';
export {
  setDiagnostics,
  sourceDiagnostics,
  splitParagraphs,
  type SourceDiagnosticsOptions
} from './source/diagnostics';
