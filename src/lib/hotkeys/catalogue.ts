/**
 * Catalogue of every keyboard-bindable command.
 *
 * One static list, two consumers:
 *
 *   - The hotkey manager iterates this to know what `dispatch` calls
 *     are legal and what default binding each id has.
 *   - The settings panel iterates it to render a row per command,
 *     grouped by `scope` / `editorKind`.
 *
 * Defaults follow the convention the user asked for: Google Docs for
 * headings (`Mod+Alt+0..6`) and list types (`Mod+Shift+7..9`), Notion
 * for inline marks (`Mod+B`, `Mod+I`) which Google Docs and most other
 * editors also agree on.
 *
 * Negative-space rules baked into the catalogue:
 *
 *   1. Editor commands MUST carry an `editorKind`. The settings UI uses
 *      that to group them and the manager uses it to refuse dispatch
 *      to the wrong editor kind. Global commands MUST NOT carry one.
 *
 *   2. `defaultBinding` is the only thing that's allowed to be `null`
 *      — it represents "no default; user can assign one". `null` is
 *      NOT a way to delete a command; remove its row from this list
 *      to do that.
 *
 *   3. Global commands carry their `run` callback inline (they don't
 *      depend on any editor). Editor commands omit `run` — the
 *      editor adapter is the one that knows how to perform them. This
 *      asymmetry is enforced at the type level (see the
 *      `CommandDefinition` union below).
 *
 *   4. Every command id must be unique. The reverse-lookup map in the
 *      store assumes uniqueness; duplicates would silently overwrite
 *      each other.
 */

import globalShortcutContract from './global-shortcuts.json';

import { openSettings } from '$lib/settings/store.svelte';
import { openSearch } from '$lib/search/store.svelte';
import { openCommandPalette } from '$lib/command-palette/store.svelte';
import {
  APP_REDO_COMMAND,
  APP_UNDO_COMMAND,
  runActiveEditorCommand,
  searchActiveNote
} from './bus.svelte';
import { openShortcutHelp } from './help.svelte';
import { isMac } from './platform';
import { isTauri } from '$lib/api/core';
import { toErrorMessage } from '$lib/api/errors';
import { pushToast } from '$lib/components/toast.svelte';
import { isMobile } from '$lib/platform';
import { pluginHotkeyCommands } from '$lib/plugins/hotkeys';
import {
  openRightSidebar,
  toggleLeftSidebar,
  toggleRightSidebar,
  ui
} from '$lib/state.svelte';
import type { CommandScope, EditorKind } from './types';
import { tUi, type UiKey } from '$lib/settings/i18n.svelte';

type BaseCommand = {
  id: string;
  defaultBinding: string | null;
} & (
  | { labelKey: UiKey }
  /** Plugin commands resolve their label through plugin i18n. */
  | { label: () => string }
);

export type GlobalCommand = BaseCommand & {
  scope: 'global';
  /**
   * Direct invocation. Runs synchronously from the manager's keydown
   * handler — keep these cheap and side-effect-safe (no async I/O
   * without a yielded `void` Promise) because the listener is on the
   * capture phase and a throw would suppress the default handling
   * without re-firing.
   *
   * Return `false` to mean "not handled" so the manager lets the
   * keystroke fall through to the browser/OS (used by "search active
   * note", which should only swallow Mod+F when it actually opens find).
   * Returning void counts as handled.
   */
  run: () => boolean | void;
};

/** Editor kinds with commands of their own, each with a group heading. */
export type CommandEditorKind = Exclude<EditorKind, 'kanban' | 'plugin'>;

export type EditorCommand = BaseCommand & {
  scope: 'editor';
  editorKind: CommandEditorKind;
};

export type CommandDefinition = GlobalCommand | EditorCommand;

export function commandLabel(cmd: CommandDefinition): string {
  return 'label' in cmd ? cmd.label() : tUi(cmd.labelKey);
}

type RootNoteKind = 'markdown' | 'freeform' | 'ink';

function runCreateRootNote(kind: RootNoteKind) {
  void import('./create-root-note')
    .then(({ createRootNote }) => createRootNote(kind))
    .catch((err) => {
      console.error('[hotkeys] failed to create note', kind, err);
    });
}

const ADD_TAG_HOTKEY_EVENT = 'mindstream:hotkeys:add-tag';

function requestAddTag() {
  void openRightSidebar()?.catch((error) => {
    console.error('[hotkeys] failed to open metadata panel', error);
  });
  if (!ui.activeNoteId || typeof window === 'undefined') return;
  setTimeout(() => {
    window.dispatchEvent(new CustomEvent(ADD_TAG_HOTKEY_EVENT));
  }, 0);
}

function runNewStickyNote() {
  void import('$lib/api/sticky-note')
    .then(({ openStickyNote }) => openStickyNote())
    .catch((err) => {
      console.error('[hotkeys] failed to open sticky note', err);
      pushToast(toErrorMessage(err), { variant: 'error' });
    });
}

function runShowApp() {
  void import('$lib/api/window').then(({ focusMainWindow }) =>
    focusMainWindow()
  );
}

export enum NativeGlobalShortcutCommandId {
  NewMarkdownNote = 'newMarkdownNote',
  NewDrawing = 'newDrawing',
  NewInkNote = 'newInkNote',
  NewStickyNote = 'newStickyNote',
  ShowApp = 'showApp'
}

export const GLOBAL_SHORTCUT_COMMAND_IDS = [
  'global.newMarkdownNote',
  'global.newDrawing',
  'global.newInkNote',
  'global.newStickyNote',
  'global.showApp'
] as const;

export type GlobalShortcutCommandId =
  (typeof GLOBAL_SHORTCUT_COMMAND_IDS)[number];

const NATIVE_GLOBAL_SHORTCUT_BY_COMMAND_ID: Record<
  GlobalShortcutCommandId,
  NativeGlobalShortcutCommandId
> = {
  'global.newMarkdownNote': NativeGlobalShortcutCommandId.NewMarkdownNote,
  'global.newDrawing': NativeGlobalShortcutCommandId.NewDrawing,
  'global.newInkNote': NativeGlobalShortcutCommandId.NewInkNote,
  'global.newStickyNote': NativeGlobalShortcutCommandId.NewStickyNote,
  'global.showApp': NativeGlobalShortcutCommandId.ShowApp
};

export function nativeGlobalShortcutCommandId(
  commandId: string
): NativeGlobalShortcutCommandId {
  if (!isGlobalShortcutCommand(commandId)) {
    throw new Error(`Unknown global shortcut command: ${commandId}`);
  }
  return NATIVE_GLOBAL_SHORTCUT_BY_COMMAND_ID[
    commandId as GlobalShortcutCommandId
  ];
}

const GLOBAL_SHORTCUT_COMMAND_ID_SET = new Set<string>(
  GLOBAL_SHORTCUT_COMMAND_IDS
);

export const GLOBAL_SHORTCUT_ONLY_COMMAND_IDS = ['global.showApp'] as const;

const GLOBAL_SHORTCUT_ONLY_COMMAND_ID_SET = new Set<string>(
  GLOBAL_SHORTCUT_ONLY_COMMAND_IDS
);

export function isGlobalShortcutCommand(
  command: CommandDefinition | string
): boolean {
  const id = typeof command === 'string' ? command : command.id;
  return GLOBAL_SHORTCUT_COMMAND_ID_SET.has(id);
}

export function isGlobalShortcutOnlyCommand(
  command: CommandDefinition | string
): boolean {
  const id = typeof command === 'string' ? command : command.id;
  return GLOBAL_SHORTCUT_ONLY_COMMAND_ID_SET.has(id);
}

/* --- Command catalogue ----------------------------------------------------- */

/**
 * The canonical list. Order is the order rows appear in the settings
 * UI within each group — kept hand-curated rather than alphabetical so
 * related operations stay visually adjacent (all six headings in a
 * row, the three list types together, etc.).
 */
export const HOTKEY_COMMANDS: CommandDefinition[] = [
  // --- Global ---------------------------------------------------------------
  {
    id: 'global.newMarkdownNote',
    scope: 'global',
    labelKey: 'hotkeys.command.global.newMarkdownNote',
    defaultBinding: globalShortcutContract.commands.find(
      (command) => command.id === 'global.newMarkdownNote'
    )!.defaultBinding,
    run: () => runCreateRootNote('markdown')
  },
  {
    id: 'global.newDrawing',
    scope: 'global',
    labelKey: 'hotkeys.command.global.newDrawing',
    defaultBinding: globalShortcutContract.commands.find(
      (command) => command.id === 'global.newDrawing'
    )!.defaultBinding,
    run: () => runCreateRootNote('freeform')
  },
  {
    id: 'global.newInkNote',
    scope: 'global',
    labelKey: 'hotkeys.command.global.newInkNote',
    defaultBinding: globalShortcutContract.commands.find(
      (command) => command.id === 'global.newInkNote'
    )!.defaultBinding,
    run: () => runCreateRootNote('ink')
  },
  {
    id: 'global.newStickyNote',
    scope: 'global',
    labelKey: 'hotkeys.command.global.newStickyNote',
    defaultBinding: globalShortcutContract.commands.find(
      (command) => command.id === 'global.newStickyNote'
    )!.defaultBinding,
    run: () => runNewStickyNote()
  },
  {
    id: 'global.openSettings',
    scope: 'global',
    labelKey: 'hotkeys.command.global.openSettings',
    // Mod+, — the universal "open preferences" shortcut on macOS and the
    // de-facto convention almost everywhere else (VS Code, Chrome).
    defaultBinding: 'mod+,',
    run: () => openSettings()
  },
  {
    id: 'global.openSearch',
    scope: 'global',
    labelKey: 'hotkeys.command.global.openSearch',
    // Mod+Shift+F — Joplin's convention for global note search. Plain
    // Mod+F is reserved for in-document find (browser/editor convention),
    // so we add Shift to disambiguate.
    defaultBinding: 'mod+shift+f',
    run: () => openSearch()
  },
  {
    id: 'global.openCommandPalette',
    scope: 'global',
    labelKey: 'hotkeys.command.global.openCommandPalette',
    // Mod+P — the Obsidian / Joplin command-palette convention. Unbound
    // elsewhere in the app, so there's no collision to disambiguate.
    defaultBinding: 'mod+p',
    run: () => openCommandPalette()
  },
  {
    id: 'global.searchActiveNote',
    scope: 'global',
    labelKey: 'hotkeys.command.global.searchActiveNote',
    // Mod+F — the universal in-document find shortcut. Routed through the
    // bus to the active note's editor, so it's authored once at app
    // level rather than per editor kind. Returns the editor's handled
    // flag so an unhandled Mod+F falls through to the browser's find.
    defaultBinding: 'mod+f',
    run: () => searchActiveNote(ui.activeNoteId)
  },
  {
    id: 'global.undo',
    scope: 'global',
    labelKey: 'hotkeys.command.global.undo',
    defaultBinding: 'mod+z',
    run: () => runActiveEditorCommand(APP_UNDO_COMMAND, ui.activeNoteId)
  },
  {
    id: 'global.redo',
    scope: 'global',
    labelKey: 'hotkeys.command.global.redo',
    defaultBinding: 'mod+shift+z',
    run: () => runActiveEditorCommand(APP_REDO_COMMAND, ui.activeNoteId)
  },
  {
    id: 'global.redoAlternate',
    scope: 'global',
    labelKey: 'hotkeys.command.global.redoAlternate',
    // Ctrl+Y is the usual second redo chord on Windows and Linux. On
    // macOS Cmd+Y belongs to other things (browser history), so it
    // stays unbound there.
    defaultBinding: isMac() ? null : 'mod+y',
    run: () => runActiveEditorCommand(APP_REDO_COMMAND, ui.activeNoteId)
  },
  {
    id: 'global.toggleNoteOverview',
    scope: 'global',
    labelKey: 'hotkeys.command.global.toggleNoteOverview',
    defaultBinding: null,
    run: () => void toggleLeftSidebar()
  },
  {
    id: 'global.toggleNoteMetadata',
    scope: 'global',
    labelKey: 'hotkeys.command.global.toggleNoteMetadata',
    defaultBinding: null,
    run: () => void toggleRightSidebar()
  },
  {
    id: 'global.addTag',
    scope: 'global',
    labelKey: 'hotkeys.command.global.addTag',
    defaultBinding: null,
    run: () => requestAddTag()
  },
  {
    id: 'global.showShortcutHelp',
    scope: 'global',
    labelKey: 'hotkeys.command.global.showShortcutHelp',
    // Ctrl+Shift+? keeps the familiar help mnemonic without stealing
    // the literal question mark from layouts where `?` already needs
    // Shift (German: Shift+ß).
    defaultBinding: 'ctrl+shift+?',
    run: () => openShortcutHelp()
  },
  {
    id: 'global.showApp',
    scope: 'global',
    labelKey: 'hotkeys.command.global.showApp',
    defaultBinding: globalShortcutContract.commands.find(
      (command) => command.id === 'global.showApp'
    )!.defaultBinding,
    run: () => runShowApp()
  },

  // --- Markdown editor ------------------------------------------------------
  {
    id: 'editor.markdown.bold',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.bold',
    defaultBinding: 'mod+b'
  },
  {
    id: 'editor.markdown.italic',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.italic',
    defaultBinding: 'mod+i'
  },
  {
    id: 'editor.markdown.strikethrough',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.strikethrough',
    defaultBinding: 'mod+shift+x'
  },
  {
    id: 'editor.markdown.inlineCode',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.inlineCode',
    defaultBinding: 'mod+e'
  },
  {
    id: 'editor.markdown.link',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.link',
    defaultBinding: 'mod+k'
  },
  {
    id: 'editor.markdown.paragraph',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.paragraph',
    // Google Docs convention: Mod+Alt+0 returns to normal text.
    defaultBinding: 'mod+alt+0'
  },
  {
    id: 'editor.markdown.h1',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.h1',
    defaultBinding: 'mod+alt+1'
  },
  {
    id: 'editor.markdown.h2',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.h2',
    defaultBinding: 'mod+alt+2'
  },
  {
    id: 'editor.markdown.h3',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.h3',
    defaultBinding: 'mod+alt+3'
  },
  {
    id: 'editor.markdown.h4',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.h4',
    defaultBinding: 'mod+alt+4'
  },
  {
    id: 'editor.markdown.h5',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.h5',
    defaultBinding: 'mod+alt+5'
  },
  {
    id: 'editor.markdown.h6',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.h6',
    defaultBinding: 'mod+alt+6'
  },
  {
    id: 'editor.markdown.orderedList',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.orderedList',
    defaultBinding: 'mod+shift+7'
  },
  {
    id: 'editor.markdown.bulletList',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.bulletList',
    // Google Docs convention: Shift+8 on the number row maps to the
    // bullet glyph for typists who learned by symbol position.
    defaultBinding: 'mod+shift+8'
  },
  {
    id: 'editor.markdown.taskList',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.taskList',
    defaultBinding: 'mod+shift+9'
  },
  {
    id: 'editor.markdown.imageBlock',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.imageBlock',
    defaultBinding: null
  },
  {
    id: 'editor.markdown.codeBlock',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.codeBlock',
    // No truly universal default for "code block" — Notion uses
    // Mod+Shift+C, VS Code uses Mod+K Ctrl+K, Google Docs has nothing
    // specific. We pick Notion's because it composes well with the
    // existing inline shortcuts and reads cleanly.
    defaultBinding: 'mod+shift+c'
  },
  {
    id: 'editor.markdown.plainText',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.plainText',
    defaultBinding: null
  },
  {
    id: 'editor.markdown.table',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.table',
    defaultBinding: null
  },
  {
    id: 'editor.markdown.math',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.math',
    defaultBinding: null
  },
  {
    id: 'editor.markdown.mermaidDiagram',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.mermaidDiagram',
    defaultBinding: null
  },
  // Block moves. Folio notes only: a classic note lets the key through.
  {
    id: 'editor.markdown.exitBlock',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.exitBlock',
    defaultBinding: 'mod+enter'
  },
  {
    id: 'editor.markdown.insertAbove',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.insertAbove',
    defaultBinding: 'mod+shift+enter'
  },
  {
    id: 'editor.markdown.moveBlockUp',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.moveBlockUp',
    defaultBinding: 'mod+arrowup'
  },
  {
    id: 'editor.markdown.moveBlockDown',
    scope: 'editor',
    editorKind: 'markdown',
    labelKey: 'hotkeys.command.editor.markdown.moveBlockDown',
    defaultBinding: 'mod+arrowdown'
  },

  // --- Ink editor -----------------------------------------------------------
  {
    id: 'editor.ink.pen',
    scope: 'editor',
    editorKind: 'ink',
    labelKey: 'hotkeys.command.editor.ink.pen',
    defaultBinding: null
  },
  {
    id: 'editor.ink.eraser',
    scope: 'editor',
    editorKind: 'ink',
    labelKey: 'hotkeys.command.editor.ink.eraser',
    defaultBinding: null
  },
  {
    id: 'editor.ink.lasso',
    scope: 'editor',
    editorKind: 'ink',
    labelKey: 'hotkeys.command.editor.ink.lasso',
    defaultBinding: null
  },
  {
    id: 'editor.ink.toggleFingerDrawing',
    scope: 'editor',
    editorKind: 'ink',
    labelKey: 'hotkeys.command.editor.ink.toggleFingerDrawing',
    defaultBinding: null
  },
  {
    id: 'editor.ink.togglePageTheme',
    scope: 'editor',
    editorKind: 'ink',
    labelKey: 'hotkeys.command.editor.ink.togglePageTheme',
    defaultBinding: null
  },
  {
    id: 'editor.ink.togglePageBackground',
    scope: 'editor',
    editorKind: 'ink',
    labelKey: 'hotkeys.command.editor.ink.togglePageBackground',
    defaultBinding: null
  },
  {
    id: 'editor.ink.clear',
    scope: 'editor',
    editorKind: 'ink',
    labelKey: 'hotkeys.command.editor.ink.clear',
    defaultBinding: null
  },

  // --- PDF viewer -----------------------------------------------------------
  {
    id: 'editor.pdf.select',
    scope: 'editor',
    editorKind: 'pdf',
    labelKey: 'hotkeys.command.editor.pdf.select',
    defaultBinding: null
  },
  {
    id: 'editor.pdf.highlight',
    scope: 'editor',
    editorKind: 'pdf',
    labelKey: 'hotkeys.command.editor.pdf.highlight',
    defaultBinding: null
  },
  {
    id: 'editor.pdf.comment',
    scope: 'editor',
    editorKind: 'pdf',
    labelKey: 'hotkeys.command.editor.pdf.comment',
    defaultBinding: null
  },
  {
    id: 'editor.pdf.pen',
    scope: 'editor',
    editorKind: 'pdf',
    labelKey: 'hotkeys.command.editor.pdf.pen',
    defaultBinding: null
  },
  {
    id: 'editor.pdf.signature',
    scope: 'editor',
    editorKind: 'pdf',
    labelKey: 'hotkeys.command.editor.pdf.signature',
    defaultBinding: null
  },
  {
    id: 'editor.pdf.deleteAnnotation',
    scope: 'editor',
    editorKind: 'pdf',
    labelKey: 'hotkeys.command.editor.pdf.deleteAnnotation',
    defaultBinding: null
  },
  {
    id: 'editor.pdf.toggleComments',
    scope: 'editor',
    editorKind: 'pdf',
    labelKey: 'hotkeys.command.editor.pdf.toggleComments',
    defaultBinding: null
  },
  {
    id: 'editor.pdf.toggleNavigator',
    scope: 'editor',
    editorKind: 'pdf',
    labelKey: 'hotkeys.command.editor.pdf.toggleNavigator',
    defaultBinding: null
  },
  {
    id: 'editor.pdf.previousPage',
    scope: 'editor',
    editorKind: 'pdf',
    labelKey: 'hotkeys.command.editor.pdf.previousPage',
    defaultBinding: null
  },
  {
    id: 'editor.pdf.nextPage',
    scope: 'editor',
    editorKind: 'pdf',
    labelKey: 'hotkeys.command.editor.pdf.nextPage',
    defaultBinding: null
  },
  {
    id: 'editor.pdf.export',
    scope: 'editor',
    editorKind: 'pdf',
    labelKey: 'hotkeys.command.editor.pdf.export',
    defaultBinding: null
  },
  {
    id: 'editor.pdf.zoomOut',
    scope: 'editor',
    editorKind: 'pdf',
    labelKey: 'hotkeys.command.editor.pdf.zoomOut',
    defaultBinding: null
  },
  {
    id: 'editor.pdf.toggleZoomMenu',
    scope: 'editor',
    editorKind: 'pdf',
    labelKey: 'hotkeys.command.editor.pdf.toggleZoomMenu',
    defaultBinding: null
  },
  {
    id: 'editor.pdf.zoomIn',
    scope: 'editor',
    editorKind: 'pdf',
    labelKey: 'hotkeys.command.editor.pdf.zoomIn',
    defaultBinding: null
  }
];

/**
 * Map id → definition. Built once at module load; the catalogue is
 * static so we don't need to invalidate.
 */
export const COMMAND_BY_ID: Record<string, CommandDefinition> =
  Object.fromEntries(HOTKEY_COMMANDS.map((c) => [c.id, c]));

/**
 * Null-safe lookup for non-keyboard callers (toolbar buttons,
 * command palette, future tray menus).
 *
 * Use this rather than reading from `COMMAND_BY_ID` directly so an
 * unknown / mistyped id surfaces as a `null` return — a runtime
 * TypeError on `cmd.run()` (because `COMMAND_BY_ID[badId]` is
 * `undefined`) is harder to debug than the missing branch you'd add
 * to handle `null` here.
 *
 * Calling pattern:
 *
 *     const cmd = commandById('editor.markdown.bold');
 *     if (cmd) emitCommand(cmd);
 *
 * That's the entire non-keyboard contract. The bus does scope routing
 * and error handling internally; callers shouldn't need to know about
 * `EditorListener`, `activeEditor`, or any of the dispatch internals.
 */
export function commandById(id: string): CommandDefinition | null {
  return (
    COMMAND_BY_ID[id] ?? pluginHotkeyCommands().find((c) => c.id === id) ?? null
  );
}

/**
 * The built-in catalogue plus every enabled plugin's app-local commands.
 * Sticky notes are windows of the desktop app, so only it lists their command.
 * Rebuilt on each call so it reflects the live set of enabled plugins. The
 * static `HOTKEY_COMMANDS` / `COMMAND_BY_ID` stay untouched; consumers that
 * must include plugin commands (dispatch, binding store, settings panel) read
 * through here instead.
 */
export function allHotkeyCommands(): CommandDefinition[] {
  const builtIn =
    isTauri() && !isMobile()
      ? HOTKEY_COMMANDS
      : HOTKEY_COMMANDS.filter((cmd) => cmd.id !== 'global.newStickyNote');
  return [...builtIn, ...pluginHotkeyCommands()];
}

/** Group commands for the settings UI. Order of groups itself matches
 *  the order ids first appear in HOTKEY_COMMANDS. Returns
 *  `[{ scope, editorKind, commands }]` so the rendering layer can
 *  iterate and never has to know about the underlying flat list. */
export interface CommandGroup {
  scope: CommandScope;
  editorKind: CommandEditorKind | null;
  commands: CommandDefinition[];
}

export type DisplayCommandGroup = CommandGroup & {
  displayScope?: 'globalShortcuts';
};

export function displayCommandGroups(
  groups: CommandGroup[],
  globalShortcutsEnabled: boolean
): DisplayCommandGroup[] {
  if (!globalShortcutsEnabled) {
    return groups
      .map((group) =>
        group.scope === 'global'
          ? {
              ...group,
              commands: group.commands.filter(
                (cmd) => !isGlobalShortcutOnlyCommand(cmd)
              )
            }
          : group
      )
      .filter((group) => group.commands.length > 0);
  }

  const next: DisplayCommandGroup[] = [];
  for (const group of groups) {
    if (group.scope !== 'global') {
      next.push(group);
      continue;
    }
    const shortcuts = group.commands.filter(isGlobalShortcutCommand);
    const application = group.commands.filter(
      (cmd) => !isGlobalShortcutCommand(cmd)
    );
    if (shortcuts.length) {
      next.push({
        scope: 'global',
        editorKind: null,
        commands: shortcuts,
        displayScope: 'globalShortcuts'
      });
    }
    if (application.length) next.push({ ...group, commands: application });
  }
  return next;
}

export function displayCommandGroupLabel(group: DisplayCommandGroup): string {
  if (group.displayScope === 'globalShortcuts') {
    return tUi('hotkeys.group.globalShortcuts');
  }
  if (group.scope === 'global' || !group.editorKind) {
    return tUi('hotkeys.group.global');
  }
  return tUi(`hotkeys.group.editor.${group.editorKind}`);
}

export function hotkeyTextMatches(query: string, terms: string[]): boolean {
  return terms.join(' ').toLowerCase().includes(query);
}

export function groupedCommands(): CommandGroup[] {
  const groups = new Map<string, CommandGroup>();
  // Include plugin commands: they're global-scope, so they fold into the
  // existing "Global" group with no new group label needed.
  for (const cmd of allHotkeyCommands()) {
    const editorKind = cmd.scope === 'editor' ? cmd.editorKind : null;
    const key = `${cmd.scope}:${editorKind ?? ''}`;
    let group = groups.get(key);
    if (!group) {
      group = { scope: cmd.scope, editorKind, commands: [] };
      groups.set(key, group);
    }
    group.commands.push(cmd);
  }
  return Array.from(groups.values());
}
