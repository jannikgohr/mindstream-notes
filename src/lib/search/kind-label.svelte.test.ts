import { afterEach, expect, it } from 'vitest';
import {
  registerPlugin,
  resetPluginRegistry,
  setPluginEnabled,
  unregisterPlugin
} from '$lib/plugins/registry.svelte';
import { kindLabel } from './kind-label';

const PLUGIN_ID = 'com.example.docs';
const KIND = `plugin.${PLUGIN_ID}.document`;

afterEach(resetPluginRegistry);

it('names the kind of a plugin that is switched off or gone', () => {
  registerPlugin({
    manifestVersion: 2,
    id: PLUGIN_ID,
    name: 'Docs',
    version: '1.0.0',
    runtime: 'wasm',
    entry: 'plugin.wasm',
    permissions: ['notes.create'],
    contributes: {
      i18n: { en: { 'notes.document': 'Document' } },
      noteKinds: [
        {
          id: 'document',
          labelKey: 'notes.document',
          render: { export: 'renderDocument' }
        }
      ]
    }
  });
  setPluginEnabled(PLUGIN_ID, false);
  expect(kindLabel(KIND)).toBe('Document');
  unregisterPlugin(PLUGIN_ID);
  expect(kindLabel(KIND)).toBe('com.example.docs.document');
});
