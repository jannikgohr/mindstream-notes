/**
 * The hotkey bus's Markdown commands that Folio runs as its own. Kept apart
 * from `session.ts` so the toolbar of classic notes can read it without
 * loading Folio.
 */
import { APP_REDO_COMMAND, APP_UNDO_COMMAND } from '$lib/hotkeys/bus.svelte';

export const FOLIO_COMMANDS: Record<string, string> = {
  [APP_UNDO_COMMAND]: 'undo',
  [APP_REDO_COMMAND]: 'redo',
  'editor.markdown.undo': 'undo',
  'editor.markdown.redo': 'redo',
  'editor.markdown.bold': 'strong',
  'editor.markdown.italic': 'em',
  'editor.markdown.strikethrough': 'strike',
  'editor.markdown.inlineCode': 'code',
  'editor.markdown.link': 'link',
  'editor.markdown.exitBlock': 'exit',
  'editor.markdown.insertAbove': 'open_above',
  'editor.markdown.moveBlockUp': 'move_up',
  'editor.markdown.moveBlockDown': 'move_down',
  'editor.markdown.paragraph': 'paragraph',
  'editor.markdown.h1': 'heading_1',
  'editor.markdown.h2': 'heading_2',
  'editor.markdown.h3': 'heading_3',
  'editor.markdown.h4': 'heading_4',
  'editor.markdown.h5': 'heading_5',
  'editor.markdown.h6': 'heading_6',
  'editor.markdown.bulletList': 'bullet_list',
  'editor.markdown.orderedList': 'numbered_list',
  'editor.markdown.taskList': 'task_list',
  'editor.markdown.codeBlock': 'code_block',
  'editor.markdown.math': 'math_block',
  'editor.markdown.mermaidDiagram': 'diagram',
  'editor.markdown.table': 'table',
  'editor.markdown.imageBlock': 'image'
};
