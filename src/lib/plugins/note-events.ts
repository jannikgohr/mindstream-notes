/**
 * Delivers note events to browser plugins. Mirror of the backend loop in
 * src-tauri/src/plugins/events.rs; the cursor and settling rules are shared in
 * storage-core. Only the tab that owns the vault can reach its storage, so
 * other tabs deliver nothing.
 */

import { isTauri } from '$lib/api/core';
import {
  pluginEventsCommit,
  pluginEventsPending
} from '$lib/api/plugin-events';
import { inkActiveRecognizer } from '$lib/api/plugin-jobs';
import { applyEffects } from './jobs';
import { pluginById, pluginNoteEvents } from './registry.svelte';
import { browserPluginSettings, runBrowserExport } from './run-script';

/** `TICK` and `BATCH` in events.rs. */
const TICK_MS = 1000;
const BATCH = 50;

/**
 * One pass over every subscription. A handler that fails still moves the
 * cursor: the event was delivered, and retrying it would block the plugin.
 */
export async function deliverNoteEvents(): Promise<void> {
  for (const { pluginId, event } of pluginNoteEvents()) {
    const settings = browserPluginSettings(pluginId);
    // Becoming the active recognizer starts the cursor over, as in events.rs.
    if (pluginById(pluginId)?.granted.includes('ink.writeRecognizedText'))
      settings.$activeRecognizer = (await inkActiveRecognizer()) === pluginId;
    const pending = await pluginEventsPending(
      pluginId,
      event.export,
      settings,
      // The registry's manifest is reactive state, which a Worker cannot clone.
      event.noteKinds && [...event.noteKinds],
      event.settleMs ?? 0,
      BATCH
    );
    for (const change of pending.changes) {
      try {
        const { effects } = await runBrowserExport(
          pluginId,
          event.export,
          { ...change },
          { noteId: change.noteId }
        );
        // A full queue keeps the event until there is room.
        if (!(await applyEffects(pluginId, effects))) break;
      } catch (err) {
        // Turned off meanwhile, so the export never ran. Keep the event.
        if (!pluginById(pluginId)?.enabled) break;
        console.warn(
          `[plugins] ${pluginId} ${event.export} failed for ${change.noteId}`,
          err
        );
      }
      await pluginEventsCommit(
        pluginId,
        event.export,
        pending.generation,
        change.revision
      );
    }
  }
}

let started = false;

export function startNoteEvents(): void {
  if (isTauri() || started) return;
  started = true;
  let running = false;
  setInterval(() => {
    if (running) return;
    running = true;
    deliverNoteEvents()
      .catch((err) => console.debug('[plugins] note events paused', err))
      .finally(() => (running = false));
  }, TICK_MS);
}
