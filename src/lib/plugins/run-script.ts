/**
 * Run a plugin export in the app's backend, or in the page for the bundled
 * Wasm plugins.
 *
 * The app hands every call to `plugins_run_script`, which merges `settings`,
 * `folders` and `now` into the input before Wasmtime runs the component (see
 * `backend_script_context` in `src-tauri/src/plugins/mod.rs`). Without the app,
 * the bundled components run in a Worker (`plugin-runner.ts`), and this module
 * builds the same context and note snapshot from the tree and the settings
 * store. Everything it sends must survive a structured clone, so reactive
 * arrays are copied.
 * Any other plugin still gets the backend's "only available in the app" error.
 */

import { isTauri } from '$lib/api/core';
import { browserStorageEnabled } from '$lib/browser/commands';
import { browserRecoveryNamespace } from '$lib/browser/vaults';
import {
  pluginsRunScript,
  type PluginNativeToolStatus
} from '$lib/api/plugins';
import { getSettingValue } from '$lib/settings/store.svelte';
import { tree } from '$lib/stores/tree.svelte';
import { inkActiveRecognizer, inkSubject } from '$lib/api/plugin-jobs';
import { noteDataIndex, noteDataSubject } from '$lib/api/plugin-note-data';
import type {
  HostEffects,
  HostInkSubject,
  HostNote,
  HostNoteDataSubject
} from './browser-host';
import { applyEffects, QUEUE_FULL } from './jobs';
import { browserProvidesTool } from './browser-tools';
import { runBundledPluginWithEffects } from './plugin-runner';
import { pluginById } from './registry.svelte';
import { pluginSettingId } from './settings-store.svelte';
import type { PluginPermission } from './types';

function granted(pluginId: string, permission: PluginPermission): boolean {
  return pluginById(pluginId)?.granted.includes(permission) ?? false;
}

/**
 * The plugin's settings as the browser passes them to its exports. A secret
 * is `true` when set, as `settings::effective` gives it in the app.
 */
export function browserPluginSettings(
  pluginId: string
): Record<string, unknown> {
  const settings: Record<string, unknown> = {};
  const sections = pluginById(pluginId)?.manifest.contributes.settings ?? [];
  for (const setting of sections.flatMap((section) => section.settings)) {
    const value = getSettingValue(pluginSettingId(pluginId, setting.id));
    if (setting.type === 'secret') {
      if (typeof value === 'string' && value !== '')
        settings[setting.id] = true;
    } else if (value !== undefined) settings[setting.id] = value;
  }
  return settings;
}

/** A setting's stored value, secrets included. Only the job host reads it. */
export function browserSettingValue(
  pluginId: string,
  settingId: string
): unknown {
  return getSettingValue(pluginSettingId(pluginId, settingId));
}

/** The context `backend_script_context` builds, from the browser's own state. */
function browserScriptContext(pluginId: string): Record<string, unknown> {
  const settings = browserPluginSettings(pluginId);
  const folders = granted(pluginId, 'notes.read')
    ? Object.values(tree.collectionsById).map((c) => ({
        id: c.id,
        name: c.name,
        parentId: c.parent_collection_id
      }))
    : [];
  return { settings, folders, now: new Date().toISOString() };
}

/** Folder names from the root down, joined with ` / `, as the backend builds them. */
function folderPath(folderId: string | null): string {
  const parts: string[] = [];
  const seen = new Set<string>();
  let current = folderId;
  while (current !== null && !seen.has(current)) {
    seen.add(current);
    const folder = tree.collectionsById[current];
    if (!folder) break;
    parts.push(folder.name);
    current = folder.parent_collection_id;
  }
  return parts.reverse().join(' / ');
}

/** The last snapshot, and the `tree.revision` it was taken at. */
let snapshot: { revision: number; notes: HostNote[] } | undefined;

/**
 * The `notes.*` snapshot `note_snapshot` takes in the backend, from
 * `active_notes`. The same array until the tree changes, which tells the
 * plugin runner that a Worker has it already.
 */
function browserNotes(pluginId: string): HostNote[] {
  if (!granted(pluginId, 'notes.read')) return [];
  const { revision } = tree;
  if (snapshot?.revision !== revision)
    snapshot = { revision, notes: takeSnapshot() };
  return snapshot.notes;
}

function takeSnapshot(): HostNote[] {
  // Worked out once per folder: a vault has far fewer folders than notes.
  const paths = new Map<string | null, string>();
  const pathOf = (id: string | null) => {
    let path = paths.get(id);
    if (path === undefined) {
      path = folderPath(id);
      paths.set(id, path);
    }
    return path;
  };
  const notes: HostNote[] = [];
  for (const note of Object.values(tree.notesById)) {
    if (!tree.isLive(note.id)) continue;
    notes.push({
      id: note.id,
      title: note.title,
      tags: [...note.tags],
      kind: note.note_kind,
      folderId: note.parent_collection_id ?? undefined,
      folderPath: pathOf(note.parent_collection_id),
      created: note.created,
      modified: note.modified
    });
  }
  return notes;
}

export async function runPluginScript(
  pluginId: string,
  exportName: string,
  input: unknown
): Promise<unknown> {
  if (isTauri()) return pluginsRunScript(pluginId, exportName, input);
  const { output, effects } = await runBrowserExport(
    pluginId,
    exportName,
    input
  );
  if (!(await applyEffects(pluginId, effects))) throw new Error(QUEUE_FULL);
  return output;
}

/** The ink note, and the page it may render, a call is about. */
export interface CallSubject {
  noteId: string;
  pageId?: string;
}

/** `ink_subject` in run_export: the snapshot behind `ink.*`. */
async function browserInk(
  pluginId: string,
  subject: CallSubject
): Promise<HostInkSubject> {
  const snapshot = await inkSubject(pluginId, subject.noteId, subject.pageId);
  let rendered: { png: Uint8Array; signature: string } | undefined;
  if (snapshot?.render) {
    if (snapshot.render.png.length > 0) {
      rendered = {
        png: new Uint8Array(snapshot.render.png),
        signature: snapshot.render.signature
      };
    } else if (snapshot.render.strokes?.length) {
      const { renderInkStrokesToPng } = await import('$lib/ink/render-png');
      const png = await renderInkStrokesToPng(snapshot.render.strokes);
      if (png) rendered = { png, signature: snapshot.render.signature };
    }
  }
  return {
    noteId: subject.noteId,
    pageId: subject.pageId,
    note: snapshot
      ? {
          editable: snapshot.editable,
          pages: snapshot.pages.map((p) => ({
            id: p.id,
            signature: p.signature,
            hasStrokes: p.hasStrokes,
            recognized: p.recognized ?? undefined
          })),
          rendered
        }
      : undefined
  };
}

/** `note_data_subject` in run_export: the snapshot behind `note-data.*`. */
async function browserNoteData(
  pluginId: string,
  noteId: string
): Promise<HostNoteDataSubject> {
  const snapshot = await noteDataSubject(pluginId, noteId);
  return {
    noteId,
    note: snapshot
      ? {
          editable: snapshot.editable,
          entries: snapshot.entries
        }
      : undefined
  };
}

/**
 * Run a bundled plugin's export in the browser, optionally about one
 * note, and return its output and the effects the caller applies once it
 * decides the call counted. Mirror of `run_export_about`.
 */
export async function runBrowserExport(
  pluginId: string,
  exportName: string,
  input: unknown,
  subject?: CallSubject
): Promise<{ output: unknown; effects: HostEffects }> {
  const plugin = pluginById(pluginId);
  if (plugin && !plugin.enabled)
    throw new Error(`plugin ${pluginId} is not enabled`);
  // Context keys win over the caller's, as they do in the backend.
  const context = browserScriptContext(pluginId);
  const merged =
    input && typeof input === 'object' && !Array.isArray(input)
      ? { ...input, ...context }
      : context;
  const granted = [...(plugin?.granted ?? [])];
  const ink =
    subject && granted.includes('ink.read')
      ? await browserInk(pluginId, subject)
      : undefined;
  const noteData =
    subject &&
    (granted.includes('noteData.read') || granted.includes('noteData.write'))
      ? await browserNoteData(pluginId, subject.noteId)
      : undefined;
  const noteIndex = granted.includes('noteData.read')
    ? await noteDataIndex(pluginId)
    : [];
  const activeRecognizer =
    granted.includes('ink.writeRecognizedText') &&
    (await inkActiveRecognizer()) === pluginId;
  // Only a plugin that may use storage pays for reading its files.
  const dataDirectory =
    browserStorageEnabled() &&
    (granted.includes('pluginStorage.read') ||
      granted.includes('pluginStorage.write'))
      ? browserRecoveryNamespace().directory
      : undefined;
  const declared = plugin?.manifest.contributes.nativeTools ?? [];
  const browserTools = granted.includes('nativeTools.runDeclared')
    ? Object.fromEntries(
        declared
          .filter((tool) => browserProvidesTool(tool.binaryName))
          .map((tool) => [tool.id, tool.binaryName])
      )
    : undefined;
  return runBundledPluginWithEffects(exportName, merged, {
    pluginId,
    granted,
    notes: browserNotes(pluginId),
    nativeTools: declared.map((tool) => tool.id),
    browserTools,
    ink,
    activeRecognizer,
    noteData,
    noteIndex,
    dataDirectory
  });
}

/**
 * `plugins_native_tool_status` in a browser: a declared tool is there when
 * the browser stands in for it (`browser-tools.ts`). Whether it loads is
 * known only once a call needs it.
 */
export function browserNativeToolStatus(
  pluginId: string,
  toolId: string
): PluginNativeToolStatus {
  const tool = pluginById(pluginId)?.manifest.contributes.nativeTools?.find(
    (candidate) => candidate.id === toolId
  );
  if (!tool)
    throw new Error(`plugin ${pluginId} declares no native tool ${toolId}`);
  return {
    pluginId,
    toolId,
    binaryName: tool.binaryName,
    available: browserProvidesTool(tool.binaryName),
    path: null
  };
}
