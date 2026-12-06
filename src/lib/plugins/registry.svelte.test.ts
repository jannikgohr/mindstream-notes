import { afterEach, describe, expect, it } from 'vitest';
import {
  allPlugins,
  markdownExtensionEnabled,
  pluginById,
  pluginCommands,
  pluginLoadError,
  pluginNoteExporters,
  pluginNoteExportersForKind,
  pluginNoteKind,
  pluginNoteKinds,
  pluginToolbarButtons,
  pluginSettingsSections,
  pluginSourceLanguage,
  pluginSourceLanguages,
  pluginTemplate,
  pluginTemplates,
  pluginTextCheckers,
  recordPluginLoadError,
  registerPlugin,
  resetPluginRegistry,
  setPluginEnabled,
  unregisterPlugin
} from './registry.svelte';
import { resolvePluginString } from './plugin-i18n';

// A manifest whose only contribution is permission-gated, so the grant is the
// only thing that decides whether it appears.
function checkerManifest(id = 'com.example.checker'): Record<string, unknown> {
  return {
    manifestVersion: 2,
    id,
    name: 'Checker',
    version: '1.0.0',
    runtime: 'manifest-only',
    permissions: ['textCheckers.contribute'],
    contributes: {
      i18n: { en: { 'checker.label': 'Checker' } },
      textCheckers: [
        {
          id: 'grammar',
          kinds: ['grammar'],
          labelKey: 'checker.label',
          endpointSetting: 'endpoint',
          protocol: {
            check: {
              path: '/check',
              encoding: 'form',
              fields: { text: 'text' }
            },
            matches: {
              list: '/matches',
              offset: '/offset',
              length: '/length',
              message: '/message'
            }
          }
        }
      ]
    }
  };
}

function manifest(id = 'com.example.templates'): Record<string, unknown> {
  return {
    manifestVersion: 2,
    id,
    name: 'Example',
    version: '1.0.0',
    runtime: 'manifest-only',
    permissions: ['notes.create'],
    contributes: {
      i18n: { en: { 'templates.meeting.name': 'Meeting notes' } },
      noteTemplates: [
        {
          id: 'meeting',
          labelKey: 'templates.meeting.name',
          noteKind: 'markdown',
          titleTemplate: '{{title}}',
          bodyTemplate: '# {{title}}'
        }
      ],
      settings: [
        {
          sectionId: 'general',
          titleKey: 'settings.general.title',
          settings: [
            {
              id: 'default-template',
              labelKey: 'settings.defaultTemplate.label',
              scope: 'V',
              type: 'toggle',
              default: true
            }
          ]
        }
      ],
      sourceLanguages: [
        {
          id: 'typst',
          aliases: ['typ'],
          extensions: ['typ'],
          provider: { type: 'host', id: 'typst' }
        }
      ],
      commands: [
        {
          id: 'new-meeting',
          labelKey: 'commands.newMeeting.label',
          action: { type: 'createTemplateNote', templateId: 'meeting' }
        }
      ]
    }
  };
}

function exporterManifest(
  id = 'com.example.exporters'
): Record<string, unknown> {
  return {
    manifestVersion: 2,
    id,
    name: 'Exporter',
    version: '1.0.0',
    runtime: 'wasm',
    entry: 'plugin.wasm',
    permissions: [],
    contributes: {
      i18n: { en: { 'export.pdf': 'PDF' } },
      noteExporters: [
        {
          id: 'pdf',
          labelKey: 'export.pdf',
          noteKind: 'markdown',
          format: 'pdf',
          export: 'exportPdf'
        }
      ]
    }
  };
}

/** A Wasm plugin that owns a note kind plus file-tree and note-editor
 *  toolbar buttons — the surfaces exercised by the selectors below. */
function kindManifest(id = 'com.example.kinds'): Record<string, unknown> {
  return {
    manifestVersion: 2,
    id,
    name: 'Kinds',
    version: '1.0.0',
    runtime: 'wasm',
    entry: 'plugin.wasm',
    permissions: ['notes.create'],
    contributes: {
      noteKinds: [
        {
          id: 'document',
          labelKey: 'notes.document',
          render: { export: 'renderDocument' }
        }
      ],
      toolbar: [
        {
          id: 'new-from-template',
          location: 'file-tree',
          labelKey: 'toolbar.newFromTemplate',
          icon: 'icons/templates.svg',
          action: { type: 'script', export: 'newFromTemplate' }
        },
        {
          id: 'editor-button',
          location: 'note-editor',
          noteKind: 'document',
          labelKey: 'toolbar.editor',
          icon: 'icons/editor.svg',
          action: { type: 'script', export: 'doEditorThing' }
        }
      ]
    }
  };
}

afterEach(() => resetPluginRegistry());

describe('note kinds', () => {
  it('flattens contributed note kinds and resolves them by stored id', () => {
    registerPlugin(kindManifest());
    const kinds = pluginNoteKinds();
    expect(kinds).toHaveLength(1);
    expect(kinds[0].noteKind).toBe('plugin.com.example.kinds.document');
    expect(kinds[0].contribution.id).toBe('document');

    expect(pluginNoteKind('plugin.com.example.kinds.document')?.pluginId).toBe(
      'com.example.kinds'
    );
    expect(pluginNoteKind('unknown')).toBeUndefined();
    expect(pluginNoteKind(null)).toBeUndefined();
  });

  it('drops note kinds from disabled plugins', () => {
    registerPlugin(kindManifest());
    setPluginEnabled('com.example.kinds', false);
    expect(pluginNoteKinds()).toHaveLength(0);
    expect(pluginNoteKind('plugin.com.example.kinds.document')).toBeUndefined();
  });
});

describe('Markdown extensions', () => {
  it('turns callouts on only while the contributing plugin is enabled', async () => {
    const { default: callouts } =
      await import('../../../plugins/callouts/manifest.json');
    expect(markdownExtensionEnabled('callouts')).toBe(false);
    registerPlugin(callouts);
    expect(markdownExtensionEnabled('callouts')).toBe(true);
    setPluginEnabled('com.mindstream.callouts', false);
    expect(markdownExtensionEnabled('callouts')).toBe(false);
  });
});

describe('toolbar buttons', () => {
  it('filters by host surface and note kind, in registration order', () => {
    registerPlugin(kindManifest());

    const fileTree = pluginToolbarButtons('file-tree');
    expect(fileTree.map((b) => b.button.id)).toEqual(['new-from-template']);

    // A note-editor query without a kind returns every note-editor button.
    expect(pluginToolbarButtons('note-editor').map((b) => b.button.id)).toEqual(
      ['editor-button']
    );

    // Scoped to the matching kind it stays; scoped to another kind it drops.
    expect(
      pluginToolbarButtons('note-editor', {
        noteKind: 'plugin.com.example.kinds.document'
      })
    ).toHaveLength(1);
    expect(
      pluginToolbarButtons('note-editor', { noteKind: 'markdown' })
    ).toHaveLength(0);
  });

  it('excludes buttons from disabled plugins', () => {
    registerPlugin(kindManifest());
    setPluginEnabled('com.example.kinds', false);
    expect(pluginToolbarButtons('file-tree')).toHaveLength(0);
  });
});

describe('registerPlugin', () => {
  it('registers a valid manifest and exposes its contributions', () => {
    registerPlugin(manifest());
    expect(allPlugins()).toHaveLength(1);
    expect(pluginTemplates()).toHaveLength(1);
    expect(pluginTemplates()[0].pluginId).toBe('com.example.templates');
    expect(pluginSettingsSections()).toHaveLength(1);
    expect(pluginCommands()).toHaveLength(1);
    expect(pluginSourceLanguages()).toHaveLength(1);
    expect(pluginNoteExporters()).toHaveLength(0);
    expect(pluginSourceLanguage('typ')?.language.id).toBe('typst');
    // Existing content can still resolve labels after disabling its plugin.
    expect(
      resolvePluginString('com.example.templates', 'templates.meeting.name')
    ).toBe('Meeting notes');
  });

  it('throws on an invalid manifest and does not register anything', () => {
    expect(() => registerPlugin({ id: 'nope' })).toThrow();
    expect(allPlugins()).toHaveLength(0);
  });

  it('replaces an existing registration on re-register', () => {
    registerPlugin(manifest());
    registerPlugin(manifest()); // same id again
    expect(allPlugins()).toHaveLength(1);
  });

  it('clears a prior load error when the plugin later registers', () => {
    recordPluginLoadError('com.example.templates', 'boom');
    expect(pluginLoadError('com.example.templates')).toBe('boom');
    registerPlugin(manifest());
    expect(pluginLoadError('com.example.templates')).toBeUndefined();
  });
});

describe('enabled/disabled filtering', () => {
  it('excludes disabled contributions but keeps their registration and labels', () => {
    registerPlugin(manifest());
    setPluginEnabled('com.example.templates', false);
    expect(allPlugins()).toHaveLength(1);
    expect(allPlugins().filter((plugin) => plugin.enabled)).toHaveLength(0);
    expect(pluginTemplates()).toHaveLength(0);
    expect(pluginSettingsSections()).toHaveLength(0);
    expect(pluginCommands()).toHaveLength(0);
    expect(pluginSourceLanguages()).toHaveLength(0);
    expect(pluginNoteExporters()).toHaveLength(0);
    // Existing content can still resolve labels after disabling its plugin.
    expect(
      resolvePluginString('com.example.templates', 'templates.meeting.name')
    ).toBe('Meeting notes');
    expect(pluginTemplate('com.example.templates', 'meeting')).toBeUndefined();
  });

  it('re-enabling restores the contributions', () => {
    registerPlugin(manifest(), { enabled: false });
    expect(pluginTemplates()).toHaveLength(0);
    setPluginEnabled('com.example.templates', true);
    expect(pluginTemplates()).toHaveLength(1);
  });

  it('exposes note exporters and filters them by note kind', () => {
    registerPlugin(exporterManifest());
    expect(pluginNoteExporters()).toHaveLength(1);
    expect(pluginNoteExportersForKind('markdown')[0].exporter.id).toBe('pdf');
    expect(pluginNoteExportersForKind('kanban')).toEqual([]);

    setPluginEnabled('com.example.exporters', false);
    expect(pluginNoteExportersForKind('markdown')).toEqual([]);
  });
});

describe('lookups and teardown', () => {
  it('resolves a single template by id', () => {
    registerPlugin(manifest());
    const ref = pluginTemplate('com.example.templates', 'meeting');
    expect(ref?.template.titleTemplate).toBe('{{title}}');
    expect(pluginTemplate('com.example.templates', 'missing')).toBeUndefined();
  });

  it('unregisterPlugin removes state entirely', () => {
    registerPlugin(manifest());
    unregisterPlugin('com.example.templates');
    expect(pluginById('com.example.templates')).toBeUndefined();
    expect(pluginTemplates()).toHaveLength(0);
  });

  it('merges templates from multiple plugins', () => {
    registerPlugin(manifest('com.a.templates'));
    registerPlugin(manifest('com.b.templates'));
    expect(pluginTemplates()).toHaveLength(2);
  });
});

describe('granted permissions vs the manifest request', () => {
  it('filters contributions by the grant, not by what the manifest asks for', () => {
    // These diverge in a real case: an update that widens its permissions is
    // gated pending re-approval while the old grant stays pinned, so the
    // manifest on disk asks for more than the record allows. The backend
    // enforces the record; the frontend has to agree, or it would surface a
    // contribution the backend would refuse to act on.
    const manifest = checkerManifest();
    registerPlugin(manifest, { enabled: true, granted: [] });
    expect(pluginTextCheckers()).toHaveLength(0);

    registerPlugin(manifest, {
      enabled: true,
      granted: ['textCheckers.contribute']
    });
    expect(pluginTextCheckers()).toHaveLength(1);
  });

  it('falls back to the manifest where there is no record to consult', () => {
    // The web build has no backend and cannot act on a permission anyway.
    registerPlugin(checkerManifest(), { enabled: true });
    expect(pluginTextCheckers()).toHaveLength(1);
  });
});
