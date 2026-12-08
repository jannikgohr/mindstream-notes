/**
 * Which plugin's documentation to show from outside its row in the plugin
 * list, such as a setting's link. `PluginDocsHost` shows it.
 */

export const pluginDocsRequest = $state<{
  current: { pluginId: string; file: string } | null;
}>({ current: null });

export function openPluginDocs(pluginId: string, file: string): void {
  pluginDocsRequest.current = { pluginId, file };
}
