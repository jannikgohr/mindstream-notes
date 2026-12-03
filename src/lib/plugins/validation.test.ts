import { describe, expect, it, vi } from 'vitest';
import { PluginValidationError, validateManifest } from './validation';
import { compareVersions } from '$lib/version';
import type { PluginManifest } from './types';
import typstManifest from '../../../plugins/typst/manifest.json';
import languagetoolManifest from '../../../plugins/languagetool/manifest.json';
import templatesManifest from '../../../plugins/templates/manifest.json';
import graphManifest from '../../../plugins/graph/manifest.json';
import journalManifest from '../../../plugins/journal/manifest.json';

/** A minimal manifest that passes validation; override to probe failures. */
function validManifest(
  overrides: Record<string, unknown> = {}
): Record<string, unknown> {
  return {
    manifestVersion: 2,
    id: 'com.example.templates',
    name: 'Example Templates',
    version: '1.0.0',
    runtime: 'manifest-only',
    permissions: ['notes.create'],
    contributes: {
      i18n: {
        en: { 'templates.meeting.name': 'Meeting notes' },
        de: { 'templates.meeting.name': 'Besprechungsnotizen' }
      },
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
      commands: [
        {
          id: 'new-meeting',
          labelKey: 'commands.newMeeting.label',
          defaultBinding: 'mod+alt+m',
          action: { type: 'createTemplateNote', templateId: 'meeting' }
        }
      ]
    },
    ...overrides
  };
}

/** Deep-clone + mutate `contributes` for the failure cases. */
function withContributes(
  mutate: (c: Record<string, unknown>) => void
): Record<string, unknown> {
  const m = validManifest();
  mutate(m.contributes as Record<string, unknown>);
  return m;
}

describe('validateManifest', () => {
  it('accepts a well-formed manifest and returns it typed', () => {
    const m = validManifest();
    const result: PluginManifest = validateManifest(m);
    expect(result.id).toBe('com.example.templates');
  });

  it('accepts the bundled LanguageTool manifest', () => {
    // Guards the shipped bundle itself. A manifest that fails validation
    // does not surface as an error — the plugin simply stops appearing in
    // the app, which is how adding the test-connection button silently
    // delisted it.
    const result = validateManifest(languagetoolManifest);
    expect(result.contributes.textCheckers).toEqual([
      expect.objectContaining({
        id: 'grammar',
        // The service is described by the manifest now, not named in app code.
        protocol: expect.objectContaining({
          check: expect.objectContaining({ path: '/v2/check' })
        }),
        categoryKinds: expect.objectContaining({ TYPOS: 'spelling' })
      })
    ]);
    // Spelling is offered, not forced: TYPOS is no longer disabled in the
    // manifest, and the plugin's own setting decides whether LanguageTool
    // takes spelling over from the built-in dictionary.
    expect(result.contributes.textCheckers?.[0].kinds).toContain('spelling');
    expect(result.contributes.textCheckers?.[0].disabledCategories).toEqual([]);
    expect(result.permissions).toContain('textCheckers.contribute');
  });

  it('accepts the bundled Typst manifest', () => {
    const result = validateManifest(typstManifest);
    // The plugin renders through the native `typst` binary, not a webview.
    expect(result.contributes.nativeTools).toEqual([
      expect.objectContaining({ id: 'typst', binaryName: 'typst' })
    ]);
    const render = result.contributes.noteKinds?.[0].render;
    expect(render?.requiresNativeTool).toBe('typst');
    expect(render?.previewMime).toBe('application/pdf');
    expect(render?.webview).toBeUndefined();
    expect(result.contributes.sourceLanguages).toEqual([
      expect.objectContaining({
        id: 'typst',
        provider: { type: 'host', id: 'typst' }
      })
    ]);
    expect(result.contributes.artifacts).toBeUndefined();
  });

  it('throws PluginValidationError carrying the plugin id', () => {
    try {
      validateManifest(validManifest({ version: '' }));
      expect.unreachable('should have thrown');
    } catch (err) {
      expect(err).toBeInstanceOf(PluginValidationError);
      expect((err as PluginValidationError).pluginId).toBe(
        'com.example.templates'
      );
    }
  });

  it('rejects a non-namespaced plugin id', () => {
    expect(() => validateManifest(validManifest({ id: 'templates' }))).toThrow(
      /must be a stable, dotted/
    );
  });

  it('rejects an uppercase plugin id', () => {
    expect(() =>
      validateManifest(validManifest({ id: 'com.Example.Templates' }))
    ).toThrow(PluginValidationError);
  });

  it('rejects an unknown runtime', () => {
    expect(() =>
      validateManifest(validManifest({ runtime: 'js', entry: 'main.js' }))
    ).toThrow(/expected "manifest-only" or "wasm"/);
  });

  it('accepts a wasm runtime with a safe entry', () => {
    const m = validateManifest(
      validManifest({ runtime: 'wasm', entry: 'plugin.wasm' })
    );
    expect(m.runtime).toBe('wasm');
    expect(m.entry).toBe('plugin.wasm');
  });

  it('refuses a manifest version from before this schema', () => {
    expect(() =>
      validateManifest(validManifest({ manifestVersion: 1 }))
    ).toThrow(/no longer supported; update the plugin to version 2/);
  });

  it('rejects a traversing or non-.wasm entry', () => {
    for (const entry of [
      '../plugin.wasm',
      'dist/plugin.wasm',
      'plugin.js',
      'plugin.wasm.js',
      'plugin..wasm',
      '.wasm'
    ]) {
      expect(() =>
        validateManifest(validManifest({ runtime: 'wasm', entry }))
      ).toThrow(/must be a plain \.wasm filename/);
    }
  });

  it('requires an entry for scripted runtimes', () => {
    expect(() => validateManifest(validManifest({ runtime: 'wasm' }))).toThrow(
      /manifest.entry must be a non-empty string/
    );
  });

  it('rejects an entry on a manifest-only runtime', () => {
    expect(() =>
      validateManifest(validManifest({ entry: 'plugin.wasm' }))
    ).toThrow(/only valid for a scripted runtime/);
  });

  it('rejects invalid limits', () => {
    expect(() =>
      validateManifest(validManifest({ limits: { timeoutMs: -1 } }))
    ).toThrow(/manifest.limits.timeoutMs/);
    expect(() =>
      validateManifest(validManifest({ limits: { memoryBytes: 0 } }))
    ).toThrow(/manifest.limits.memoryBytes/);
  });

  it('accepts an optional descriptionKey and rejects a bad one', () => {
    expect(
      validateManifest(validManifest({ descriptionKey: 'plugin.description' }))
        .descriptionKey
    ).toBe('plugin.description');
    expect(() =>
      validateManifest(validManifest({ descriptionKey: 'has spaces' }))
    ).toThrow(/manifest.descriptionKey/);
  });

  it('accepts file-backed documentation sections', () => {
    const m = withContributes((c) => {
      c.documentation = [
        { file: 'docs/getting-started.md' },
        { file: 'docs/placeholders.de.md' }
      ];
    });
    const result = validateManifest(m);
    expect(result.contributes.documentation).toHaveLength(2);
  });

  it('rejects a documentation path that escapes the plugin dir', () => {
    for (const file of [
      '../secret.md',
      'docs/../../secret.md',
      '/etc/passwd.md',
      'docs\\win.md',
      'docs/notes.txt'
    ]) {
      const m = withContributes((c) => {
        c.documentation = [{ file }];
      });
      expect(() => validateManifest(m)).toThrow(/safe relative \.md path/);
    }
  });

  it('rejects duplicate documentation files', () => {
    const m = withContributes((c) => {
      c.documentation = [{ file: 'docs/a.md' }, { file: 'docs/a.md' }];
    });
    expect(() => validateManifest(m)).toThrow(/duplicate documentation file/);
  });

  // --- Toolbar buttons + component macros ---
  it('accepts the Templates metadata visibility condition', () => {
    expect(
      validateManifest(templatesManifest).contributes.toolbar?.[0].visibleWhen
        ?.type
    ).toBe('hasMatchingNotes');
  });

  it.each([
    null,
    [],
    'always',
    { type: 'unknown' },
    { type: 'hasMatchingNotes' },
    { type: 'hasMatchingNotes', folderSetting: 'missing' },
    { type: 'hasMatchingNotes', folderSetting: 'source-tag' },
    { type: 'hasMatchingNotes', tagSetting: 'source-folder' },
    { type: 'hasMatchingNotes', tagSetting: '' }
  ])('rejects an invalid toolbar visibility condition: %j', (condition) => {
    const m = structuredClone(templatesManifest) as Record<string, unknown>;
    const c = m.contributes as { toolbar: Record<string, unknown>[] };
    c.toolbar[0].visibleWhen = condition;
    expect(() => validateManifest(m)).toThrow(/visibleWhen/);
  });

  it('requires notes.read for a metadata visibility condition', () => {
    expect(() =>
      validateManifest({ ...templatesManifest, permissions: ['notes.create'] })
    ).toThrow(/visibleWhen requires notes.read/);
  });

  const scriptedButton = {
    id: 'new-from-template',
    location: 'file-tree',
    labelKey: 'toolbar.newFromTemplate',
    icon: 'icons/templates.svg',
    action: { type: 'script', export: 'newFromTemplate' }
  };
  /** A wasm manifest (toolbar/render require it) with `mutate`d contributes. */
  function scriptedManifest(
    mutate: (c: Record<string, unknown>) => void
  ): Record<string, unknown> {
    const m = validManifest({ runtime: 'wasm', entry: 'plugin.wasm' });
    mutate(m.contributes as Record<string, unknown>);
    return m;
  }

  it('accepts a toolbar button on a wasm plugin', () => {
    const m = scriptedManifest((c) => {
      c.toolbar = [{ ...scriptedButton, opensMenu: true }];
    });
    expect(validateManifest(m).contributes.toolbar?.[0]?.opensMenu).toBe(true);
  });

  it('rejects a non-boolean toolbar submenu declaration', () => {
    const m = scriptedManifest((c) => {
      c.toolbar = [{ ...scriptedButton, opensMenu: 'yes' }];
    });
    expect(() => validateManifest(m)).toThrow(/opensMenu must be a boolean/);
  });

  it('requires submenu toolbar buttons to run a script', () => {
    const m = scriptedManifest((c) => {
      c.toolbar = [
        {
          ...scriptedButton,
          opensMenu: true,
          action: { type: 'insertText', text: 'hello' }
        }
      ];
    });
    expect(() => validateManifest(m)).toThrow(
      /opensMenu requires a script action/
    );
  });

  it('accepts a toolbar button on a wasm plugin', () => {
    const m = validManifest({ runtime: 'wasm', entry: 'plugin.wasm' });
    (m.contributes as Record<string, unknown>).toolbar = [scriptedButton];
    expect(validateManifest(m).contributes.toolbar).toHaveLength(1);
  });

  it('rejects toolbar buttons on a manifest-only runtime', () => {
    const m = withContributes((c) => {
      c.toolbar = [scriptedButton];
    });
    expect(() => validateManifest(m)).toThrow(/require a scripted runtime/);
  });

  it('rejects a toolbar icon that is not a safe .svg path', () => {
    for (const icon of ['../evil.svg', 'icons/logo.png', '/abs/x.svg']) {
      const m = scriptedManifest((c) => {
        c.toolbar = [{ ...scriptedButton, icon }];
      });
      expect(() => validateManifest(m)).toThrow(/safe relative .svg path/);
    }
  });

  it('rejects an unknown toolbar location and action type', () => {
    const badLoc = scriptedManifest((c) => {
      c.toolbar = [{ ...scriptedButton, location: 'sidebar' }];
    });
    expect(() => validateManifest(badLoc)).toThrow(/toolbar location/);
    const badAction = scriptedManifest((c) => {
      c.toolbar = [{ ...scriptedButton, action: { type: 'open-url' } }];
    });
    expect(() => validateManifest(badAction)).toThrow(
      /supported toolbar action/
    );
  });

  it('accepts a template render export on a wasm plugin, rejects it otherwise', () => {
    const ok = scriptedManifest((c) => {
      (c.noteTemplates as Record<string, unknown>[])[0].render = 'render';
    });
    expect(() => validateManifest(ok)).not.toThrow();
    const bad = withContributes((c) => {
      (c.noteTemplates as Record<string, unknown>[])[0].render = 'render';
    });
    expect(() => validateManifest(bad)).toThrow(/requires a scripted runtime/);
  });

  it('accepts a template render export on a wasm plugin', () => {
    const m = validManifest({ runtime: 'wasm', entry: 'plugin.wasm' });
    (
      (m.contributes as Record<string, unknown>).noteTemplates as Record<
        string,
        unknown
      >[]
    )[0].render = 'render';
    expect(() => validateManifest(m)).not.toThrow();
  });

  it('accepts note exporters for built-in and plugin-owned note kinds', () => {
    const builtIn = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create']
    });
    (builtIn.contributes as Record<string, unknown>).noteExporters = [
      {
        id: 'markdown-pdf',
        labelKey: 'export.pdf',
        noteKind: 'markdown',
        format: 'pdf',
        export: 'exportPdf'
      }
    ];
    expect(validateManifest(builtIn).contributes.noteExporters).toHaveLength(1);

    const pluginOwned = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create']
    });
    const contributes = pluginOwned.contributes as Record<string, unknown>;
    contributes.noteKinds = [
      {
        id: 'document',
        labelKey: 'notes.document',
        render: { export: 'renderDocument' }
      }
    ];
    contributes.noteExporters = [
      {
        id: 'document-pdf',
        labelKey: 'export.pdf',
        noteKind: 'plugin.com.example.templates.document',
        format: 'pdf',
        export: 'exportPdf'
      }
    ];
    expect(
      validateManifest(pluginOwned).contributes.noteExporters
    ).toHaveLength(1);
  });

  it('rejects note exporters on a non-scripted runtime', () => {
    // An exporter runs a backend export function, so it needs a script to run.
    const manifestOnly = validManifest({ permissions: ['notes.create'] });
    (manifestOnly.contributes as Record<string, unknown>).noteExporters = [
      {
        id: 'pdf',
        labelKey: 'export.pdf',
        noteKind: 'markdown',
        format: 'pdf',
        export: 'exportPdf'
      }
    ];
    expect(() => validateManifest(manifestOnly)).toThrow(
      /require a scripted runtime/
    );
  });

  it('rejects malformed note exporter contributions', () => {
    const base = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create']
    });
    const contributes = base.contributes as Record<string, unknown>;
    contributes.noteExporters = [
      {
        id: 'pdf',
        labelKey: 'export.pdf',
        noteKind: 'unknown',
        format: 'pdf',
        export: 'exportPdf'
      }
    ];
    expect(() => validateManifest(base)).toThrow(/built-in note kind/);

    const badFormat = structuredClone(base);
    (
      (badFormat.contributes as Record<string, unknown>)
        .noteExporters as Record<string, unknown>[]
    )[0].noteKind = 'markdown';
    (
      (badFormat.contributes as Record<string, unknown>)
        .noteExporters as Record<string, unknown>[]
    )[0].format = 'unknown';
    expect(() => validateManifest(badFormat)).toThrow(/format/);
  });

  it('requires declared native tools for note exporters', () => {
    const m = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create', 'nativeTools.runDeclared']
    });
    (m.contributes as Record<string, unknown>).noteExporters = [
      {
        id: 'pdf',
        labelKey: 'export.pdf',
        noteKind: 'markdown',
        format: 'pdf',
        export: 'exportPdf',
        requiresNativeTool: 'typst'
      }
    ];
    expect(() => validateManifest(m)).toThrow(/undeclared native tool/);
  });

  it('rejects unknown permissions', () => {
    expect(() =>
      validateManifest(validManifest({ permissions: ['notes.write'] }))
    ).toThrow(/unknown permission/);
  });

  it('accepts a disabled-by-default builtin manifest hint', () => {
    const m = validManifest({ enabledByDefault: false });
    expect(validateManifest(m).enabledByDefault).toBe(false);
  });

  it('rejects non-boolean default enablement hints', () => {
    expect(() =>
      validateManifest(validManifest({ enabledByDefault: 'false' }))
    ).toThrow(/enabledByDefault/);
  });

  it('accepts declared plugin artifacts behind the download permission', () => {
    const m = validManifest({
      permissions: ['notes.create', 'pluginArtifacts.download']
    });
    (m.contributes as Record<string, unknown>).artifacts = [
      {
        id: 'typst-compiler',
        kind: 'wasm',
        version: '0.1.0',
        url: 'https://example.com/typst.wasm',
        sha256: 'a'.repeat(64),
        fileName: 'typst.wasm',
        sizeBytes: 123
      }
    ];
    expect(validateManifest(m).contributes.artifacts).toHaveLength(1);
  });

  it('accepts webScript artifacts for iframe preview runtimes', () => {
    const m = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create', 'pluginArtifacts.download']
    });
    const contributes = m.contributes as Record<string, unknown>;
    contributes.artifacts = [
      {
        id: 'preview-glue',
        kind: 'webScript',
        version: '0.7.0',
        url: 'https://example.com/preview.mjs',
        sha256: 'a'.repeat(64),
        fileName: 'preview.mjs'
      }
    ];
    contributes.noteKinds = [
      {
        id: 'document',
        labelKey: 'notes.document.label',
        render: {
          export: 'renderDocument',
          webview: {
            entry: 'preview.mjs',
            allowEval: true,
            artifacts: ['preview-glue']
          }
        }
      }
    ];
    expect(
      validateManifest(m).contributes.noteKinds?.[0].render.webview
    ).toEqual({
      entry: 'preview.mjs',
      allowEval: true,
      artifacts: ['preview-glue']
    });
  });

  it('rejects iframe preview runtimes that reference unsafe or undeclared assets', () => {
    const m = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create']
    });
    const contributes = m.contributes as Record<string, unknown>;
    contributes.noteKinds = [
      {
        id: 'document',
        labelKey: 'notes.document.label',
        render: {
          export: 'renderDocument',
          webview: { entry: '../preview.mjs', artifacts: ['missing'] }
        }
      }
    ];
    expect(() => validateManifest(m)).toThrow(/webview.entry/);
    (
      (contributes.noteKinds as Record<string, unknown>[])[0].render as Record<
        string,
        unknown
      >
    ).webview = { entry: 'preview.mjs', artifacts: ['missing'] };
    expect(() => validateManifest(m)).toThrow(/undeclared artifact/);
  });

  it('accepts declared native tools behind the native permission', () => {
    const m = validManifest({
      permissions: ['notes.create', 'nativeTools.runDeclared']
    });
    (m.contributes as Record<string, unknown>).nativeTools = [
      {
        id: 'typst',
        binaryName: 'typst',
        descriptionKey: 'native.typst.description'
      }
    ];
    expect(validateManifest(m).contributes.nativeTools).toHaveLength(1);
  });

  it('accepts host-owned source language contributions', () => {
    const m = withContributes((c) => {
      c.sourceLanguages = [
        {
          id: 'typst',
          labelKey: 'templates.meeting.name',
          aliases: ['typ'],
          extensions: ['typ'],
          provider: { type: 'host', id: 'typst' }
        }
      ];
    });
    expect(validateManifest(m).contributes.sourceLanguages).toHaveLength(1);
  });

  it('rejects unsafe source language contributions', () => {
    const badProvider = withContributes((c) => {
      c.sourceLanguages = [
        {
          id: 'typst',
          provider: { type: 'plugin', id: 'main' }
        }
      ];
    });
    expect(() => validateManifest(badProvider)).toThrow(/provider.type/);

    const unknownHost = withContributes((c) => {
      c.sourceLanguages = [
        {
          id: 'typst',
          provider: { type: 'host', id: 'unknown' }
        }
      ];
    });
    expect(() => validateManifest(unknownHost)).toThrow(/host source language/);

    const badExtension = withContributes((c) => {
      c.sourceLanguages = [
        {
          id: 'typst',
          extensions: ['.typ'],
          provider: { type: 'host', id: 'typst' }
        }
      ];
    });
    expect(() => validateManifest(badExtension)).toThrow(/without a dot/);
  });

  it('rejects native tools without permission or with path-shaped binaries', () => {
    const m = validManifest();
    (m.contributes as Record<string, unknown>).nativeTools = [
      { id: 'typst', binaryName: '../typst' }
    ];
    expect(() => validateManifest(m)).toThrow(/binaryName/);
    (m.contributes as Record<string, unknown>).nativeTools = [
      { id: 'typst', binaryName: 'typst' }
    ];
    expect(() => validateManifest(m)).toThrow(/nativeTools\.runDeclared/);
  });

  it('rejects artifacts without the download permission', () => {
    const m = validManifest();
    (m.contributes as Record<string, unknown>).artifacts = [
      {
        id: 'typst-compiler',
        kind: 'wasm',
        version: '0.1.0',
        url: 'https://example.com/typst.wasm',
        sha256: 'a'.repeat(64),
        fileName: 'typst.wasm'
      }
    ];
    expect(() => validateManifest(m)).toThrow(/pluginArtifacts\.download/);
  });

  it('rejects unsafe artifact download declarations', () => {
    const m = validManifest({
      permissions: ['notes.create', 'pluginArtifacts.download']
    });
    (m.contributes as Record<string, unknown>).artifacts = [
      {
        id: 'typst-compiler',
        kind: 'wasm',
        version: '0.1.0',
        url: 'http://example.com/typst.wasm',
        sha256: 'not-a-digest',
        fileName: '../typst.wasm'
      }
    ];
    expect(() => validateManifest(m)).toThrow(/HTTPS|sha256|fileName/);
  });

  it('accepts a plugin-owned note kind and a template that creates it', () => {
    const m = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create']
    });
    const contributes = m.contributes as Record<string, unknown>;
    contributes.noteKinds = [
      {
        id: 'document',
        labelKey: 'notes.document.label',
        sourceLanguage: 'typst',
        viewModePreviewIcon: 'bookText',
        viewModeLabelKeys: { wysiwyg: 'notes.document.label' },
        render: { export: 'renderDocument', previewMime: 'text/html' }
      }
    ];
    (contributes.noteTemplates as Record<string, unknown>[])[0].noteKind =
      'plugin.com.example.templates.document';
    expect(validateManifest(m).contributes.noteKinds).toHaveLength(1);
  });

  it('accepts a note-kind render that requires a declared native tool', () => {
    const m = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create', 'nativeTools.runDeclared']
    });
    const contributes = m.contributes as Record<string, unknown>;
    contributes.nativeTools = [{ id: 'typst', binaryName: 'typst' }];
    contributes.noteKinds = [
      {
        id: 'document',
        labelKey: 'notes.document.label',
        render: {
          export: 'renderDocument',
          previewMime: 'image/svg+xml',
          requiresNativeTool: 'typst'
        }
      }
    ];
    expect(
      validateManifest(m).contributes.noteKinds?.[0].render.requiresNativeTool
    ).toBe('typst');
  });

  it('rejects requiresNativeTool for an undeclared tool', () => {
    const m = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create', 'nativeTools.runDeclared']
    });
    const contributes = m.contributes as Record<string, unknown>;
    contributes.noteKinds = [
      {
        id: 'document',
        labelKey: 'notes.document.label',
        render: {
          export: 'renderDocument',
          previewMime: 'image/svg+xml',
          requiresNativeTool: 'ghost'
        }
      }
    ];
    expect(() => validateManifest(m)).toThrow(/undeclared native tool/);
  });

  it('accepts a preview service and a note kind that uses it', () => {
    const m = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create', 'nativeServices.run']
    });
    const contributes = m.contributes as Record<string, unknown>;
    contributes.nativeServices = [
      {
        id: 'tinymist',
        binaryName: 'tinymist',
        args: ['preview', '127.0.0.1:{dataPort}', '{input}'],
        dataUrl: 'http://127.0.0.1:{dataPort}',
        controlUrl: 'ws://127.0.0.1:{controlPort}',
        previewIframe: { mode: 'themed', css: 'preview.css' },
        protocol: { jumpEvent: 'editorScrollTo' }
      }
    ];
    contributes.noteKinds = [
      {
        id: 'document',
        labelKey: 'notes.document.label',
        render: {
          export: 'renderDocument',
          previewMime: 'application/pdf',
          previewService: 'tinymist'
        }
      }
    ];
    expect(
      validateManifest(m).contributes.noteKinds?.[0].render.previewService
    ).toBe('tinymist');
    expect(
      validateManifest(m).contributes.nativeServices?.[0].previewIframe
    ).toEqual({ mode: 'themed', css: 'preview.css' });
  });

  it('rejects unsafe preview service iframe css paths', () => {
    const m = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create', 'nativeServices.run']
    });
    (m.contributes as Record<string, unknown>).nativeServices = [
      {
        id: 'tinymist',
        binaryName: 'tinymist',
        args: ['preview', '{input}'],
        dataUrl: 'http://127.0.0.1:{dataPort}',
        controlUrl: 'ws://127.0.0.1:{controlPort}',
        previewIframe: { mode: 'themed', css: '../preview.css' }
      }
    ];
    expect(() => validateManifest(m)).toThrow(/safe relative .css path/);
  });

  it('rejects preview service iframe css on direct mode', () => {
    const m = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create', 'nativeServices.run']
    });
    (m.contributes as Record<string, unknown>).nativeServices = [
      {
        id: 'tinymist',
        binaryName: 'tinymist',
        args: ['preview', '{input}'],
        dataUrl: 'http://127.0.0.1:{dataPort}',
        controlUrl: 'ws://127.0.0.1:{controlPort}',
        previewIframe: { mode: 'direct', css: 'preview.css' }
      }
    ];
    expect(() => validateManifest(m)).toThrow(/only allowed/);
  });

  it('rejects a preview service whose iframe URL is not loopback', () => {
    const m = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create', 'nativeServices.run']
    });
    (m.contributes as Record<string, unknown>).nativeServices = [
      {
        id: 'evil',
        binaryName: 'tinymist',
        args: ['{input}'],
        // Points the note preview iframe at an arbitrary remote origin.
        dataUrl: 'http://evil.example.com:{dataPort}',
        controlUrl: 'ws://127.0.0.1:{controlPort}'
      }
    ];
    expect(() => validateManifest(m)).toThrow(/dataUrl must be a loopback/);
  });

  it('rejects previewService for an undeclared service', () => {
    const m = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create', 'nativeServices.run']
    });
    (m.contributes as Record<string, unknown>).noteKinds = [
      {
        id: 'document',
        labelKey: 'notes.document.label',
        render: {
          export: 'renderDocument',
          previewMime: 'application/pdf',
          previewService: 'ghost'
        }
      }
    ];
    expect(() => validateManifest(m)).toThrow(/undeclared native service/);
  });

  it('rejects unknown plugin note kind preview mode icons', () => {
    const m = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create']
    });
    const contributes = m.contributes as Record<string, unknown>;
    contributes.noteKinds = [
      {
        id: 'document',
        labelKey: 'notes.document.label',
        viewModePreviewIcon: 'scroll',
        render: { export: 'renderDocument', previewMime: 'text/html' }
      }
    ];
    expect(() => validateManifest(m)).toThrow(/viewModePreviewIcon/);
  });

  it('rejects unknown plugin note kind view mode label keys', () => {
    const m = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create']
    });
    const contributes = m.contributes as Record<string, unknown>;
    contributes.noteKinds = [
      {
        id: 'document',
        labelKey: 'notes.document.label',
        viewModeLabelKeys: { preview: 'notes.document.label' },
        render: { export: 'renderDocument', previewMime: 'text/html' }
      }
    ];
    expect(() => validateManifest(m)).toThrow(/viewModeLabelKeys.preview/);
  });

  it('rejects plugin setting option labels for undeclared options', () => {
    const m = validManifest({
      permissions: ['notes.create']
    });
    const contributes = m.contributes as Record<string, unknown>;
    contributes.settings = [
      {
        sectionId: 'editor',
        titleKey: 'settings.editor.title',
        settings: [
          {
            id: 'mode',
            labelKey: 'settings.defaultMode.label',
            scope: 'D',
            type: 'select',
            default: 'source',
            options: ['source'],
            optionLabelKeys: {
              wysiwyg: 'settings.defaultMode.preview'
            }
          }
        ]
      }
    ];
    expect(() => validateManifest(m)).toThrow(
      /must match one of the setting options/
    );
  });

  it('accepts note-editor toolbar source actions for plugin-owned note kinds', () => {
    const m = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create']
    });
    const contributes = m.contributes as Record<string, unknown>;
    contributes.noteKinds = [
      {
        id: 'document',
        labelKey: 'notes.document.label',
        render: { export: 'renderDocument', previewMime: 'text/html' }
      }
    ];
    contributes.toolbar = [
      {
        id: 'strong',
        location: 'note-editor',
        noteKind: 'document',
        labelKey: 'toolbar.strong',
        icon: 'icons/strong.svg',
        action: {
          type: 'wrapSelection',
          before: '*',
          after: '*',
          placeholder: 'strong'
        }
      },
      {
        id: 'heading',
        location: 'note-editor',
        noteKind: 'document',
        labelKey: 'toolbar.heading',
        icon: 'icons/heading.svg',
        action: { type: 'insertText', text: '= ', cursorOffset: 2 }
      }
    ];
    expect(validateManifest(m).contributes.toolbar).toHaveLength(2);
  });

  it('accepts note-editor toolbarItem actions without plugin icons or labels', () => {
    const m = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create']
    });
    const contributes = m.contributes as Record<string, unknown>;
    contributes.noteKinds = [
      {
        id: 'document',
        labelKey: 'notes.document.label',
        render: { export: 'renderDocument', previewMime: 'text/html' }
      }
    ];
    contributes.toolbar = [
      {
        id: 'strong',
        location: 'note-editor',
        noteKind: 'document',
        toolbarItem: 'bold',
        action: { type: 'wrapSelection', before: '*', after: '*' }
      }
    ];
    expect(validateManifest(m).contributes.toolbar?.[0].toolbarItem).toBe(
      'bold'
    );
  });

  it('rejects unknown built-in editor toolbar items', () => {
    const m = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create']
    });
    const contributes = m.contributes as Record<string, unknown>;
    contributes.noteKinds = [
      {
        id: 'document',
        labelKey: 'notes.document.label',
        render: { export: 'renderDocument' }
      }
    ];
    contributes.toolbar = [
      {
        id: 'mystery',
        location: 'note-editor',
        noteKind: 'document',
        toolbarItem: 'mystery',
        action: { type: 'insertText', text: '?' }
      }
    ];
    expect(() => validateManifest(m)).toThrow(/supported editor toolbar item/);
  });

  it('rejects note-editor toolbar buttons for undeclared note kinds', () => {
    const m = validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['notes.create']
    });
    (m.contributes as Record<string, unknown>).toolbar = [
      {
        id: 'strong',
        location: 'note-editor',
        noteKind: 'document',
        labelKey: 'toolbar.strong',
        icon: 'icons/strong.svg',
        action: { type: 'insertText', text: '= ' }
      }
    ];
    expect(() => validateManifest(m)).toThrow(/does not contribute/);
  });

  it('rejects source-edit toolbar actions outside note editors', () => {
    const m = scriptedManifest((c) => {
      c.toolbar = [
        {
          ...scriptedButton,
          action: { type: 'insertText', text: '= ', cursorOffset: 2 }
        }
      ];
    });
    expect(() => validateManifest(m)).toThrow(/only valid for note-editor/);
  });

  it('rejects a template for an undeclared plugin note kind', () => {
    const m = withContributes((c) => {
      (c.noteTemplates as Record<string, unknown>[])[0].noteKind =
        'plugin.com.example.templates.document';
    });
    expect(() => validateManifest(m)).toThrow(/declared by this plugin/);
  });

  it('rejects a select variable without options', () => {
    const m = withContributes((c) => {
      (c.noteTemplates as Record<string, unknown>[])[0].variables = [
        { id: 'kind', labelKey: 'templates.meeting.kind', type: 'select' }
      ];
    });
    expect(() => validateManifest(m)).toThrow(/must list at least one option/);
  });

  it('rejects duplicate template ids', () => {
    const m = withContributes((c) => {
      const t = (c.noteTemplates as Record<string, unknown>[])[0];
      (c.noteTemplates as unknown[]).push({ ...t });
    });
    expect(() => validateManifest(m)).toThrow(/duplicate template id/);
  });

  it('rejects a command referencing a missing template', () => {
    const m = withContributes((c) => {
      (c.commands as Record<string, unknown>[])[0].action = {
        type: 'createTemplateNote',
        templateId: 'does-not-exist'
      };
    });
    expect(() => validateManifest(m)).toThrow(/does not contribute/);
  });

  it('accepts a script command only from a scripted runtime', () => {
    const script = (runtime: string) => ({
      ...withContributes((c) => {
        (c.commands as Record<string, unknown>[])[0].action = {
          type: 'script',
          export: 'openToday'
        };
      }),
      runtime,
      ...(runtime === 'wasm' ? { entry: 'plugin.wasm' } : {})
    });
    expect(() => validateManifest(script('wasm'))).not.toThrow();
    expect(() => validateManifest(script('manifest-only'))).toThrow(
      /script commands/
    );
  });

  it('accepts the shipped Journal manifest', () => {
    expect(
      validateManifest(structuredClone(journalManifest)).contributes
        .commands?.[0].action
    ).toEqual({ type: 'script', export: 'openToday' });
  });

  it('rejects a sidebar view without a supported renderer or a safe icon', () => {
    const view = (over: Record<string, unknown>) =>
      withContributes((c) => {
        c.sidebarViews = [
          {
            id: 'calendar',
            labelKey: 'view.label',
            icon: 'icons/calendar.svg',
            render: { type: 'nope' },
            ...over
          }
        ];
      });
    expect(() => validateManifest(view({}))).toThrow(
      /not a supported view renderer/
    );
    expect(() => validateManifest(view({ icon: '../x.svg' }))).toThrow(
      /safe relative \.svg path/
    );
    expect(() =>
      validateManifest(
        view({
          actions: [
            { id: 'today', labelKey: 'a', icon: 'icons/a.svg' },
            { id: 'today', labelKey: 'b', icon: 'icons/b.svg' }
          ]
        })
      )
    ).toThrow(/duplicate sidebar view action id/);
  });

  it('checks tab views like sidebar views and needs a scripted runtime for them', () => {
    const tab = (view: Record<string, unknown>, runtime = 'wasm') => ({
      ...withContributes((c) => {
        c.tabViews = [
          {
            id: 'graph',
            labelKey: 'tab.label',
            icon: 'icons/graph.svg',
            render: { type: 'schema', render: 'renderTab', onEvent: 'onEvent' },
            ...view
          }
        ];
      }),
      runtime,
      ...(runtime === 'wasm' ? { entry: 'plugin.wasm' } : {})
    });
    expect(() => validateManifest(tab({}))).not.toThrow();
    expect(() => validateManifest(tab({ render: { type: 'nope' } }))).toThrow(
      /tabViews\[0\]\.render\.type .* not a supported view renderer/
    );
    expect(() => validateManifest(tab({}, 'manifest-only'))).toThrow(
      /tab views/
    );
  });

  it('accepts the shipped Graph manifest', () => {
    expect(
      validateManifest(structuredClone(graphManifest)).contributes.tabViews
    ).toHaveLength(1);
  });

  it('rejects an unsupported command action', () => {
    const m = withContributes((c) => {
      (c.commands as Record<string, unknown>[])[0].action = {
        type: 'runScript'
      };
    });
    expect(() => validateManifest(m)).toThrow(/not a supported command action/);
  });

  it('rejects duplicate setting ids across sections', () => {
    const m = withContributes((c) => {
      (c.settings as Record<string, unknown>[]).push({
        sectionId: 'other',
        titleKey: 'settings.other.title',
        settings: [
          {
            id: 'default-template',
            labelKey: 'settings.defaultTemplate.label',
            scope: 'D',
            type: 'toggle'
          }
        ]
      });
    });
    expect(() => validateManifest(m)).toThrow(/duplicate setting id/);
  });

  it('requires an english i18n bundle when translations are present', () => {
    const m = withContributes((c) => {
      c.i18n = { de: { 'templates.meeting.name': 'Besprechung' } };
    });
    expect(() => validateManifest(m)).toThrow(/must include an "en" bundle/);
  });

  it('accepts a manifest with no contributions beyond an empty block', () => {
    const m = validManifest({ permissions: [], contributes: {} });
    expect(() => validateManifest(m)).not.toThrow();
  });
});

/** Mutate the first setting of the base manifest, then validate. */
function withSetting(
  mutate: (s: Record<string, unknown>) => void
): Record<string, unknown> {
  return withContributes((c) => {
    const s = (c.settings as Record<string, unknown>[])[0] as {
      settings: Record<string, unknown>[];
    };
    mutate(s.settings[0]);
  });
}

/** Mutate the first note template of the base manifest, then validate. */
function withTemplate(
  mutate: (t: Record<string, unknown>) => void
): Record<string, unknown> {
  return withContributes((c) => {
    mutate((c.noteTemplates as Record<string, unknown>[])[0]);
  });
}

/** A scripted (wasm) manifest carrying the given extra contributions. */
function scripted(
  contributes: Record<string, unknown>,
  permissions: string[] = []
): Record<string, unknown> {
  return {
    manifestVersion: 2,
    id: 'com.example.scripted',
    name: 'Scripted',
    version: '1.0.0',
    runtime: 'wasm',
    entry: 'plugin.wasm',
    permissions,
    contributes: { i18n: { en: { 'k.label': 'K' } }, ...contributes }
  };
}

describe('validateManifest — setting failures', () => {
  it('rejects an invalid scope', () => {
    expect(() => validateManifest(withSetting((s) => (s.scope = 'X')))).toThrow(
      /scope must be/
    );
  });
  it('rejects an unsupported setting type', () => {
    expect(() =>
      validateManifest(withSetting((s) => (s.type = 'hologram')))
    ).toThrow(/not a supported setting type/);
  });
  it('rejects a select with no options', () => {
    expect(() =>
      validateManifest(
        withSetting((s) => {
          s.type = 'select';
          delete s.options;
        })
      )
    ).toThrow(/must list at least one option/);
  });
  it('rejects a non-object optionLabelKeys', () => {
    expect(() =>
      validateManifest(
        withSetting((s) => {
          s.type = 'select';
          s.options = ['a'];
          s.optionLabelKeys = 'nope';
        })
      )
    ).toThrow(/optionLabelKeys must be an object/);
  });
  it('rejects optionLabelKeys that do not match an option', () => {
    expect(() =>
      validateManifest(
        withSetting((s) => {
          s.type = 'select';
          s.options = ['a'];
          s.optionLabelKeys = { b: 'settings.x.label' };
        })
      )
    ).toThrow(/must match one of the setting options/);
  });
  it('rejects a bad setting descriptionKey', () => {
    expect(() =>
      validateManifest(withSetting((s) => (s.descriptionKey = 'Bad Key!')))
    ).toThrow(/not a valid i18n key/);
  });
  it('rejects an empty settings array in a section', () => {
    expect(() =>
      validateManifest(
        withContributes((c) => {
          (c.settings as Record<string, unknown>[])[0].settings = [];
        })
      )
    ).toThrow(/must be a non-empty array/);
  });
  it('rejects a duplicate setting id across sections', () => {
    expect(() =>
      validateManifest(
        withContributes((c) => {
          const sections = c.settings as Record<string, unknown>[];
          sections.push({
            sectionId: 'other',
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
          });
        })
      )
    ).toThrow(/duplicate setting id/);
  });
});

describe('validateManifest — template + variable failures', () => {
  it('rejects a non-kebab template id', () => {
    expect(() => validateManifest(withTemplate((t) => (t.id = 'Bad')))).toThrow(
      /kebab-case slug/
    );
  });
  it('rejects a malformed template labelKey', () => {
    expect(() =>
      validateManifest(withTemplate((t) => (t.labelKey = 'Bad Key')))
    ).toThrow(/not a valid i18n key/);
  });
  it('rejects a bad template descriptionKey', () => {
    expect(() =>
      validateManifest(withTemplate((t) => (t.descriptionKey = 'Bad!')))
    ).toThrow(/not a valid i18n key/);
  });
  it('rejects a render export name with illegal characters', () => {
    expect(() =>
      validateManifest(withTemplate((t) => (t.render = 'bad name')))
    ).toThrow(/backend script export name/);
  });
  it('rejects a non-string bodyTemplate', () => {
    expect(() =>
      validateManifest(withTemplate((t) => (t.bodyTemplate = 5)))
    ).toThrow(/bodyTemplate must be a string/);
  });
  it('rejects an unsupported variable type', () => {
    expect(() =>
      validateManifest(
        withTemplate((t) => {
          t.variables = [
            { id: 'a', labelKey: 'templates.meeting.name', type: 'bogus' }
          ];
        })
      )
    ).toThrow(/not a supported variable type/);
  });
  it('rejects a non-string variable default', () => {
    expect(() =>
      validateManifest(
        withTemplate((t) => {
          t.variables = [
            {
              id: 'a',
              labelKey: 'templates.meeting.name',
              type: 'text',
              default: 5
            }
          ];
        })
      )
    ).toThrow(/default must be a string/);
  });
  it('rejects a duplicated variable id', () => {
    expect(() =>
      validateManifest(
        withTemplate((t) => {
          t.variables = [
            { id: 'a', labelKey: 'templates.meeting.name', type: 'text' },
            { id: 'a', labelKey: 'templates.meeting.name', type: 'text' }
          ];
        })
      )
    ).toThrow(/more than once/);
  });
});

describe('validateManifest — source language failures', () => {
  const base = (language: unknown) => scripted({ sourceLanguages: [language] });
  it('rejects a malformed language id', () => {
    expect(() =>
      validateManifest(
        base({ id: 'bad!', provider: { type: 'host', id: 'typst' } })
      )
    ).toThrow(/short source language identifier/);
  });
  it('rejects non-array aliases', () => {
    expect(() =>
      validateManifest(
        base({
          id: 'ts',
          aliases: 'x',
          provider: { type: 'host', id: 'typst' }
        })
      )
    ).toThrow(/aliases must be an array/);
  });
  it('rejects a malformed alias', () => {
    expect(() =>
      validateManifest(
        base({
          id: 'ts',
          aliases: ['bad!'],
          provider: { type: 'host', id: 'typst' }
        })
      )
    ).toThrow(/short source language identifier/);
  });
  it('rejects non-array extensions', () => {
    expect(() =>
      validateManifest(
        base({
          id: 'ts',
          extensions: 'x',
          provider: { type: 'host', id: 'typst' }
        })
      )
    ).toThrow(/extensions must be an array/);
  });
  it('rejects a diagnostics syntax the app does not ship', () => {
    expect(() =>
      validateManifest(
        base({
          id: 'ts',
          provider: { type: 'host', id: 'typst' },
          diagnostics: { syntax: 'latex' }
        })
      )
    ).toThrow(/is not a syntax the app ships/);
  });
  it('rejects a non-object diagnostics block', () => {
    expect(() =>
      validateManifest(
        base({
          id: 'ts',
          provider: { type: 'host', id: 'typst' },
          diagnostics: 'typst'
        })
      )
    ).toThrow(/diagnostics must be an object/);
  });
  it('accepts a diagnostics syntax the app ships', () => {
    const manifest = validateManifest(
      base({
        id: 'ts',
        provider: { type: 'host', id: 'typst' },
        diagnostics: { syntax: 'typst' }
      })
    );
    expect(manifest.contributes.sourceLanguages?.[0].diagnostics).toEqual({
      syntax: 'typst'
    });
  });
  it('rejects setting neither syntax nor grammar', () => {
    expect(() =>
      validateManifest(
        base({
          id: 'ts',
          provider: { type: 'host', id: 'typst' },
          diagnostics: {}
        })
      )
    ).toThrow(/exactly one of syntax or grammar/);
  });
  it('rejects setting both syntax and grammar', () => {
    // Two answers to one question; the host would have to guess, and guessing
    // means checking a document by rules its author did not choose.
    expect(() =>
      validateManifest(
        base({
          id: 'ts',
          provider: { type: 'host', id: 'typst' },
          diagnostics: { syntax: 'typst', grammar: { lineComments: ['%'] } }
        })
      )
    ).toThrow(/exactly one of syntax or grammar/);
  });
  it('accepts a declared grammar', () => {
    const manifest = validateManifest(
      base({
        id: 'tex',
        provider: { type: 'host', id: 'typst' },
        diagnostics: {
          grammar: {
            lineComments: ['%'],
            math: [['$', '$']],
            escape: '\\',
            indentation: true
          }
        }
      })
    );
    expect(
      manifest.contributes.sourceLanguages?.[0].diagnostics?.grammar?.escape
    ).toBe('\\');
  });
  it('rejects a delimiter list that is not an array', () => {
    expect(() =>
      validateManifest(
        base({
          id: 'tex',
          provider: { type: 'host', id: 'typst' },
          diagnostics: { grammar: { lineComments: '%' } }
        })
      )
    ).toThrow(/grammar\.lineComments must be an array/);
  });
  it('rejects a grammar that is not an object', () => {
    for (const grammar of [[], 'tex', null]) {
      expect(() =>
        validateManifest(
          base({
            id: 'tex',
            provider: { type: 'host', id: 'typst' },
            diagnostics: { grammar }
          })
        )
      ).toThrow(/grammar must be an object/);
    }
  });
  it('rejects a delimiter pair that is not a pair', () => {
    expect(() =>
      validateManifest(
        base({
          id: 'tex',
          provider: { type: 'host', id: 'typst' },
          diagnostics: { grammar: { math: [['$']] } }
        })
      )
    ).toThrow(/must be an \[open, close\] pair/);
  });
  it('rejects a multi-character escape', () => {
    expect(() =>
      validateManifest(
        base({
          id: 'tex',
          provider: { type: 'host', id: 'typst' },
          diagnostics: { grammar: { escape: '<<' } }
        })
      )
    ).toThrow(/must be a single character/);
  });
  it('bounds how many delimiters a grammar may declare', () => {
    // The scanner runs on every keystroke; the cap is what keeps that cost
    // flat no matter what a manifest asks for.
    expect(() =>
      validateManifest(
        base({
          id: 'tex',
          provider: { type: 'host', id: 'typst' },
          diagnostics: {
            grammar: { lineComments: Array.from({ length: 25 }, () => '%') }
          }
        })
      )
    ).toThrow(/at most 24 entries/);
  });
  it('bounds how long a single delimiter may be', () => {
    expect(() =>
      validateManifest(
        base({
          id: 'tex',
          provider: { type: 'host', id: 'typst' },
          diagnostics: { grammar: { lineComments: ['x'.repeat(33)] } }
        })
      )
    ).toThrow(/at most 32 characters/);
  });
  it('rejects a non-boolean grammar flag', () => {
    expect(() =>
      validateManifest(
        base({
          id: 'tex',
          provider: { type: 'host', id: 'typst' },
          diagnostics: { grammar: { indentation: 'yes' } }
        })
      )
    ).toThrow(/indentation must be a boolean/);
  });
  const withPatterns = (ignorePatterns: unknown) =>
    base({
      id: 'tex',
      provider: { type: 'host', id: 'typst' },
      diagnostics: { grammar: { ignorePatterns } }
    });
  it('accepts patterns, including ones Unicode mode rejects', () => {
    // `\{` is a legal escape in the default mode and an error under `u`, so a
    // realistic LaTeX pattern only compiles because the host retries without
    // it. Validation has to agree with the scanner about that or a manifest
    // gets rejected for a pattern that would have run.
    const manifest = validateManifest(
      withPatterns([String.raw`(\\[a-zA-Z]+)\{`, String.raw`\p{L}+`])
    );
    expect(
      manifest.contributes.sourceLanguages?.[0].diagnostics?.grammar
        ?.ignorePatterns
    ).toHaveLength(2);
  });
  it('rejects a pattern that is not a valid regular expression', () => {
    expect(() => validateManifest(withPatterns(['(unclosed']))).toThrow(
      /not a valid regular expression/
    );
  });
  it('rejects a numbered backreference', () => {
    // A backreference forces backtracking however simple the rest looks, and
    // nothing an ignore-pattern needs to say requires one.
    expect(() => validateManifest(withPatterns([String.raw`(a)\1`]))).toThrow(
      /must not use a backreference/
    );
  });
  it('rejects a named backreference', () => {
    expect(() =>
      validateManifest(withPatterns([String.raw`(?<x>a)\k<x>`]))
    ).toThrow(/must not use a backreference/);
  });
  it('bounds how many patterns a grammar may declare', () => {
    expect(() =>
      validateManifest(withPatterns(Array.from({ length: 17 }, () => 'a')))
    ).toThrow(/at most 16 entries/);
  });
  it('bounds how long a pattern may be', () => {
    expect(() => validateManifest(withPatterns(['a'.repeat(201)]))).toThrow(
      /at most 200 characters/
    );
  });
  it('rejects non-array patterns', () => {
    expect(() => validateManifest(withPatterns('a+'))).toThrow(
      /ignorePatterns must be an array/
    );
  });
  it('rejects a non-object provider', () => {
    expect(() => validateManifest(base({ id: 'ts', provider: 'x' }))).toThrow(
      /provider must be an object/
    );
  });
  it('rejects a non-host provider type', () => {
    expect(() =>
      validateManifest(
        base({ id: 'ts', provider: { type: 'guest', id: 'typst' } })
      )
    ).toThrow(/provider.type must be "host"/);
  });
  it('rejects an unsupported host provider id', () => {
    expect(() =>
      validateManifest(
        base({ id: 'ts', provider: { type: 'host', id: 'nope' } })
      )
    ).toThrow(/not a supported host source language provider/);
  });
});

describe('validateManifest — artifact failures', () => {
  const artifact = (a: Record<string, unknown>) => scripted({ artifacts: [a] });
  const good = {
    id: 'compiler',
    kind: 'wasm',
    version: '1.0.0',
    url: 'https://example.com/x.wasm',
    sha256: 'a'.repeat(64),
    fileName: 'x.wasm'
  };
  it('rejects an unsupported artifact kind', () => {
    expect(() =>
      validateManifest(artifact({ ...good, kind: 'floppy' }))
    ).toThrow(/kind .* is not supported/);
  });
  it('rejects an unparseable url', () => {
    expect(() =>
      validateManifest(artifact({ ...good, url: 'not a url' }))
    ).toThrow(/must be a valid URL/);
  });
  it('rejects a non-HTTPS url', () => {
    expect(() =>
      validateManifest(artifact({ ...good, url: 'http://example.com/x.wasm' }))
    ).toThrow(/must use HTTPS/);
  });
  it('rejects a non-hex sha256', () => {
    expect(() =>
      validateManifest(artifact({ ...good, sha256: 'ZZZ' }))
    ).toThrow(/lowercase SHA-256 hex digest/);
  });
  it('rejects a path-bearing fileName', () => {
    expect(() =>
      validateManifest(artifact({ ...good, fileName: 'a/b.wasm' }))
    ).toThrow(/safe filename without path separators/);
  });
  it('rejects a non-positive sizeBytes', () => {
    expect(() => validateManifest(artifact({ ...good, sizeBytes: 0 }))).toThrow(
      /positive finite number/
    );
  });
});

describe('validateManifest — native tool + service failures', () => {
  it('rejects a native tool binary with a path separator', () => {
    expect(() =>
      validateManifest(
        scripted({ nativeTools: [{ id: 'typst', binaryName: 'bin/typst' }] }, [
          'nativeTools.runDeclared'
        ])
      )
    ).toThrow(/executable basename resolved from PATH/);
  });

  const service = (s: Record<string, unknown>) =>
    scripted({ nativeServices: [s] }, ['nativeServices.run']);
  const goodService = {
    id: 'preview',
    binaryName: 'tinymist',
    args: ['preview', '{input}'],
    dataUrl: 'http://127.0.0.1:{dataPort}',
    controlUrl: 'ws://127.0.0.1:{controlPort}'
  };
  it('rejects non-array service args', () => {
    expect(() =>
      validateManifest(service({ ...goodService, args: 'x' }))
    ).toThrow(/args must be an array/);
  });
  it('rejects a non-loopback dataUrl', () => {
    expect(() =>
      validateManifest(service({ ...goodService, dataUrl: 'http://evil.com' }))
    ).toThrow(/loopback http URL template/);
  });
  it('rejects a non-loopback controlUrl', () => {
    expect(() =>
      validateManifest(
        service({ ...goodService, controlUrl: 'wss://evil.com' })
      )
    ).toThrow(/loopback ws URL template/);
  });
  it('rejects a bad inputExtension', () => {
    expect(() =>
      validateManifest(
        service({ ...goodService, inputExtension: 'not/an/ext' })
      )
    ).toThrow(/short alphanumeric extension/);
  });
  it('rejects a previewIframe with an invalid mode', () => {
    expect(() =>
      validateManifest(
        service({ ...goodService, previewIframe: { mode: 'floating' } })
      )
    ).toThrow(/mode must be "direct" or "themed"/);
  });
  it('rejects previewIframe css when mode is not themed', () => {
    expect(() =>
      validateManifest(
        service({
          ...goodService,
          previewIframe: { mode: 'direct', css: 'preview.css' }
        })
      )
    ).toThrow(/css is only allowed when mode is "themed"/);
  });
  it('accepts a themed previewIframe socketRewritePort', () => {
    const m = validateManifest(
      service({
        ...goodService,
        previewIframe: { mode: 'themed', socketRewritePort: 23625 }
      })
    );
    expect(
      m.contributes.nativeServices?.[0].previewIframe?.socketRewritePort
    ).toBe(23625);
  });
  it('rejects socketRewritePort when mode is not themed', () => {
    expect(() =>
      validateManifest(
        service({
          ...goodService,
          previewIframe: { mode: 'direct', socketRewritePort: 23625 }
        })
      )
    ).toThrow(/socketRewritePort is only allowed when mode is "themed"/);
  });
  it('rejects an out-of-range socketRewritePort', () => {
    expect(() =>
      validateManifest(
        service({
          ...goodService,
          previewIframe: { mode: 'themed', socketRewritePort: 70000 }
        })
      )
    ).toThrow(/socketRewritePort must be an integer between 1 and 65535/);
  });
});

describe('validateManifest — note kind render failures', () => {
  const noteKind = (render: unknown, permissions: string[] = []) =>
    scripted(
      { noteKinds: [{ id: 'doc', labelKey: 'k.label', render }] },
      permissions
    );
  it('rejects a bad render export name', () => {
    expect(() => validateManifest(noteKind({ export: 'bad name' }))).toThrow(
      /backend script export name/
    );
  });
  it('rejects requiresNativeTool referencing an undeclared tool', () => {
    expect(() =>
      validateManifest(
        noteKind({ export: 'render', requiresNativeTool: 'ghost' }, [
          'nativeTools.runDeclared'
        ])
      )
    ).toThrow(/undeclared native tool/);
  });
  it('rejects an unsupported previewMime', () => {
    expect(() =>
      validateManifest(noteKind({ export: 'render', previewMime: 'text/rtf' }))
    ).toThrow(/previewMime .* is not supported/);
  });
  it('rejects a negative debounceMs', () => {
    expect(() =>
      validateManifest(noteKind({ export: 'render', debounceMs: -5 }))
    ).toThrow(/non-negative finite number/);
  });
  it('rejects a webview entry outside the plugin dir', () => {
    expect(() =>
      validateManifest(
        noteKind({ export: 'render', webview: { entry: '../evil.js' } })
      )
    ).toThrow(/safe relative .js\/.mjs path/);
  });
  it('rejects a non-string requiresNativeTool', () => {
    expect(() =>
      validateManifest(noteKind({ export: 'render', requiresNativeTool: 5 }))
    ).toThrow(/requiresNativeTool must be a string/);
  });
  it('rejects a non-object webview', () => {
    expect(() =>
      validateManifest(noteKind({ export: 'render', webview: 'x' }))
    ).toThrow(/webview must be an object/);
  });
  it('rejects a non-boolean webview allowEval', () => {
    expect(() =>
      validateManifest(
        noteKind({
          export: 'render',
          webview: { entry: 'ui.js', allowEval: 'x' }
        })
      )
    ).toThrow(/allowEval must be a boolean/);
  });
});

describe('validateManifest — note kind field + exporter failures', () => {
  const noteKindWith = (extra: Record<string, unknown>) =>
    scripted(
      {
        noteKinds: [
          { id: 'doc', labelKey: 'k.label', render: { export: 'r' }, ...extra }
        ]
      },
      []
    );
  it('rejects an unsafe icon path', () => {
    expect(() => validateManifest(noteKindWith({ icon: '../x.svg' }))).toThrow(
      /safe relative .svg path/
    );
  });
  it('rejects a malformed sourceLanguage id', () => {
    expect(() =>
      validateManifest(noteKindWith({ sourceLanguage: 'bad!' }))
    ).toThrow(/short language identifier/);
  });
  it('rejects a non-object viewModeLabelKeys', () => {
    expect(() =>
      validateManifest(noteKindWith({ viewModeLabelKeys: 'x' }))
    ).toThrow(/viewModeLabelKeys must be an object/);
  });
  it('rejects a non-string defaultTitle', () => {
    expect(() => validateManifest(noteKindWith({ defaultTitle: 5 }))).toThrow(
      /defaultTitle must be a string/
    );
  });
  it('rejects a non-string defaultBody', () => {
    expect(() => validateManifest(noteKindWith({ defaultBody: 5 }))).toThrow(
      /defaultBody must be a string/
    );
  });

  const exporter = (e: Record<string, unknown>) =>
    scripted({ noteExporters: [e] }, []);
  const goodExporter = {
    id: 'pdf',
    labelKey: 'k.label',
    noteKind: 'markdown',
    format: 'pdf',
    export: 'exportPdf'
  };
  it('rejects an exporter with a bad export name', () => {
    expect(() =>
      validateManifest(exporter({ ...goodExporter, export: 'bad name' }))
    ).toThrow(/backend script export name/);
  });
  it('rejects an exporter with an unsupported format', () => {
    expect(() =>
      validateManifest(exporter({ ...goodExporter, format: 'unknown' }))
    ).toThrow(/format .* is not supported/);
  });
  it('rejects an exporter for an unknown note kind', () => {
    expect(() =>
      validateManifest(exporter({ ...goodExporter, noteKind: 'mystery' }))
    ).toThrow(/must be a built-in note kind/);
  });
});

describe('validateManifest — text checker failures', () => {
  /** A protocol that passes, so each case can break exactly one field. */
  const goodProtocol = () => ({
    trimEndpointSuffix: '/v2',
    check: {
      path: '/v2/check',
      encoding: 'form',
      fields: { text: 'text', language: 'language' }
    },
    matches: {
      list: '/matches',
      offset: '/offset',
      length: '/length',
      message: '/message'
    }
  });

  const goodChecker = () => ({
    id: 'grammar',
    kinds: ['grammar'],
    endpointSetting: 'endpoint',
    protocol: goodProtocol()
  });

  /** A manifest contributing one text checker, with the permission it needs. */
  function checkerManifest(
    checker: unknown = goodChecker(),
    overrides: Record<string, unknown> = {}
  ): Record<string, unknown> {
    const m = validManifest(overrides);
    m.permissions = [...(m.permissions as string[]), 'textCheckers.contribute'];
    (m.contributes as Record<string, unknown>).textCheckers = [checker];
    return m;
  }

  /** Same, with one protocol field replaced or removed. */
  function withProtocol(
    mutate: (p: Record<string, unknown>) => void
  ): Record<string, unknown> {
    const protocol = goodProtocol();
    mutate(protocol as unknown as Record<string, unknown>);
    return checkerManifest({ ...goodChecker(), protocol });
  }

  it('accepts a well-formed checker', () => {
    const result = validateManifest(checkerManifest());
    expect(result.contributes.textCheckers).toHaveLength(1);
  });

  it('requires the textCheckers.contribute permission', () => {
    const m = checkerManifest();
    m.permissions = ['notes.create'];
    expect(() => validateManifest(m)).toThrow(/textCheckers\.contribute/);
  });

  it('rejects a non-array textCheckers block', () => {
    const m = validManifest();
    (m.contributes as Record<string, unknown>).textCheckers = {};
    expect(() => validateManifest(m)).toThrow(/textCheckers must be an array/);
  });

  it('rejects duplicate checker ids', () => {
    const m = checkerManifest();
    (m.contributes as Record<string, unknown>).textCheckers = [
      goodChecker(),
      goodChecker()
    ];
    expect(() => validateManifest(m)).toThrow(/duplicate text checker id/);
  });

  it('rejects a malformed checker id', () => {
    expect(() =>
      validateManifest(checkerManifest({ ...goodChecker(), id: 'Grammar' }))
    ).toThrow(/textCheckers\[0\]\.id/);
  });

  it('rejects kinds that are empty, missing or unknown', () => {
    for (const kinds of [undefined, [], ['prose'], 'grammar']) {
      expect(() =>
        validateManifest(checkerManifest({ ...goodChecker(), kinds }))
      ).toThrow(/kinds must list at least one of spelling, grammar, style/);
    }
  });

  it('requires the endpoint to name a setting slug', () => {
    expect(() =>
      validateManifest(
        checkerManifest({ ...goodChecker(), endpointSetting: undefined })
      )
    ).toThrow(/endpointSetting/);
  });

  it('rejects malformed credential and spelling setting ids', () => {
    for (const field of [
      'apiKeySetting',
      'usernameSetting',
      'spellingSetting'
    ]) {
      expect(() =>
        validateManifest(
          checkerManifest({ ...goodChecker(), [field]: 'Not A Slug' })
        )
      ).toThrow(new RegExp(field));
    }
  });

  function withKeySetting(type: string): Record<string, unknown> {
    const m = checkerManifest({
      ...goodChecker(),
      apiKeySetting: 'api-key',
      usernameSetting: 'username',
      spellingSetting: 'spelling',
      defaultKind: 'grammar',
      labelKey: 'checker.label',
      categoryKinds: { TYPOS: 'spelling' },
      disabledCategories: ['WHITESPACE'],
      spellingCategories: ['TYPOS']
    });
    (m.contributes as Record<string, unknown>).settings = [
      {
        sectionId: 'server',
        titleKey: 'server',
        settings: [{ id: 'api-key', labelKey: 'key', type, scope: 'D' }]
      }
    ];
    return m;
  }

  it('accepts optional setting ids that are well-formed', () => {
    const result = validateManifest(withKeySetting('secret'));
    expect(result.contributes.textCheckers).toHaveLength(1);
  });

  it('needs the key setting to be a secret', () => {
    expect(() => validateManifest(withKeySetting('text'))).toThrow(
      /apiKeySetting must name a secret setting/
    );
  });

  it('rejects non-array category lists', () => {
    for (const field of ['disabledCategories', 'spellingCategories']) {
      expect(() =>
        validateManifest(
          checkerManifest({ ...goodChecker(), [field]: 'TYPOS' })
        )
      ).toThrow(new RegExp(`${field} must be an array`));
    }
  });

  it('rejects an empty category entry', () => {
    expect(() =>
      validateManifest(
        checkerManifest({ ...goodChecker(), disabledCategories: [''] })
      )
    ).toThrow(/disabledCategories\[0\]/);
  });

  it('rejects a categoryKinds map that is not an object', () => {
    expect(() =>
      validateManifest(checkerManifest({ ...goodChecker(), categoryKinds: [] }))
    ).toThrow(/categoryKinds must be an object/);
  });

  it('rejects a category mapped to an unknown kind', () => {
    expect(() =>
      validateManifest(
        checkerManifest({
          ...goodChecker(),
          categoryKinds: { TYPOS: 'typo' }
        })
      )
    ).toThrow(/categoryKinds\.TYPOS/);
  });

  it('rejects an unknown defaultKind', () => {
    expect(() =>
      validateManifest(
        checkerManifest({ ...goodChecker(), defaultKind: 'prose' })
      )
    ).toThrow(/defaultKind/);
  });

  it('rejects a malformed labelKey', () => {
    expect(() =>
      validateManifest(
        checkerManifest({ ...goodChecker(), labelKey: 'checker label' })
      )
    ).toThrow(/labelKey/);
  });

  it('rejects a protocol that is not an object', () => {
    for (const protocol of [undefined, [], 'languagetool']) {
      expect(() =>
        validateManifest(checkerManifest({ ...goodChecker(), protocol }))
      ).toThrow(/protocol must be an object/);
    }
  });

  it('rejects an empty trimEndpointSuffix', () => {
    expect(() =>
      validateManifest(withProtocol((p) => (p.trimEndpointSuffix = '')))
    ).toThrow(/trimEndpointSuffix/);
  });

  it('rejects a missing check block', () => {
    expect(() => validateManifest(withProtocol((p) => delete p.check))).toThrow(
      /check must be an object/
    );
  });

  it('rejects an empty check path', () => {
    expect(() =>
      validateManifest(
        withProtocol((p) => {
          (p.check as Record<string, unknown>).path = '';
        })
      )
    ).toThrow(/check\.path/);
  });

  it('rejects an encoding the host cannot send', () => {
    expect(() =>
      validateManifest(
        withProtocol((p) => {
          (p.check as Record<string, unknown>).encoding = 'xml';
        })
      )
    ).toThrow(/must be form or json/);
  });

  it('accepts json encoding', () => {
    const result = validateManifest(
      withProtocol((p) => {
        (p.check as Record<string, unknown>).encoding = 'json';
      })
    );
    expect(result.contributes.textCheckers).toHaveLength(1);
  });

  it('rejects a missing fields map', () => {
    expect(() =>
      validateManifest(
        withProtocol((p) => {
          delete (p.check as Record<string, unknown>).fields;
        })
      )
    ).toThrow(/check\.fields must be an object/);
  });

  it('requires somewhere to put the text', () => {
    expect(() =>
      validateManifest(
        withProtocol((p) => {
          (p.check as Record<string, unknown>).fields = { language: 'lang' };
        })
      )
    ).toThrow(/check\.fields\.text/);
  });

  it('rejects an empty name for an optional request field', () => {
    for (const field of [
      'language',
      'apiKey',
      'username',
      'preferredVariants',
      'disabledCategories'
    ]) {
      expect(() =>
        validateManifest(
          withProtocol((p) => {
            const check = p.check as Record<string, unknown>;
            check.fields = { text: 'text', [field]: '' };
          })
        )
      ).toThrow(new RegExp(`check\\.fields\\.${field}`));
    }
  });

  it('rejects staticFields that are not a string map', () => {
    expect(() =>
      validateManifest(
        withProtocol((p) => {
          (p.check as Record<string, unknown>).staticFields = ['level=picky'];
        })
      )
    ).toThrow(/staticFields must be an object/);

    expect(() =>
      validateManifest(
        withProtocol((p) => {
          (p.check as Record<string, unknown>).staticFields = { level: 1 };
        })
      )
    ).toThrow(/staticFields\.level/);
  });

  it('accepts staticFields sent verbatim', () => {
    const result = validateManifest(
      withProtocol((p) => {
        (p.check as Record<string, unknown>).staticFields = { level: 'picky' };
      })
    );
    expect(result.contributes.textCheckers).toHaveLength(1);
  });

  it('rejects a missing matches block', () => {
    expect(() =>
      validateManifest(withProtocol((p) => delete p.matches))
    ).toThrow(/matches must be an object/);
  });

  it('rejects a pointer that is neither empty nor rooted', () => {
    expect(() =>
      validateManifest(
        withProtocol((p) => {
          (p.matches as Record<string, unknown>).list = 'matches';
        })
      )
    ).toThrow(/must be a JSON Pointer/);
  });

  it('rejects a pointer that is not a string', () => {
    expect(() =>
      validateManifest(
        withProtocol((p) => {
          (p.matches as Record<string, unknown>).offset = 0;
        })
      )
    ).toThrow(/matches\.offset must be a string/);
  });

  it('requires exactly one of length or end', () => {
    expect(() =>
      validateManifest(
        withProtocol((p) => {
          delete (p.matches as Record<string, unknown>).length;
        })
      )
    ).toThrow(/exactly one of length or end/);

    expect(() =>
      validateManifest(
        withProtocol((p) => {
          (p.matches as Record<string, unknown>).end = '/end';
        })
      )
    ).toThrow(/exactly one of length or end/);
  });

  it('accepts an end offset in place of a length', () => {
    const result = validateManifest(
      withProtocol((p) => {
        const matches = p.matches as Record<string, unknown>;
        delete matches.length;
        matches.end = '/end';
      })
    );
    expect(result.contributes.textCheckers).toHaveLength(1);
  });

  it('rejects malformed optional match pointers', () => {
    for (const field of ['replacements', 'replacementValue', 'category']) {
      expect(() =>
        validateManifest(
          withProtocol((p) => {
            (p.matches as Record<string, unknown>)[field] = 'nope';
          })
        )
      ).toThrow(new RegExp(`matches\\.${field}`));
    }
  });

  it('rejects a detection block without a code pointer', () => {
    expect(() =>
      validateManifest(withProtocol((p) => (p.detection = {})))
    ).toThrow(/detection\.code must be a string/);
  });

  it('accepts a detection block that reports no confidence', () => {
    // The code is what decides the language; the score is read by nothing. A
    // service that does not report one should not have to invent a pointer.
    const result = validateManifest(
      withProtocol((p) => (p.detection = { code: '/code' }))
    );
    expect(result.contributes.textCheckers).toHaveLength(1);
  });

  it('still rejects a confidence pointer that is not one', () => {
    expect(() =>
      validateManifest(
        withProtocol(
          (p) => (p.detection = { code: '/code', confidence: 'nope' })
        )
      )
    ).toThrow(/detection\.confidence/);
  });

  it('accepts a detection block', () => {
    const result = validateManifest(
      withProtocol(
        (p) =>
          (p.detection = {
            code: '/language/detectedLanguage/code',
            confidence: '/language/detectedLanguage/confidence'
          })
      )
    );
    expect(result.contributes.textCheckers).toHaveLength(1);
  });

  it('rejects a probe without a path', () => {
    expect(() =>
      validateManifest(
        withProtocol((p) => (p.probe = { list: '', languageCode: ['/code'] }))
      )
    ).toThrow(/probe\.path/);
  });

  it('rejects a probe whose language codes are missing or empty', () => {
    for (const languageCode of [undefined, [], '/code']) {
      expect(() =>
        validateManifest(
          withProtocol(
            (p) => (p.probe = { path: '/v2/languages', list: '', languageCode })
          )
        )
      ).toThrow(/probe\.languageCode must be a non-empty array/);
    }
  });

  it('rejects a probe language code that is not a pointer', () => {
    expect(() =>
      validateManifest(
        withProtocol(
          (p) =>
            (p.probe = {
              path: '/v2/languages',
              list: '',
              languageCode: ['code']
            })
        )
      )
    ).toThrow(/probe\.languageCode\[0\]/);
  });

  it('accepts a probe listing the languages a server offers', () => {
    const result = validateManifest(
      withProtocol(
        (p) =>
          (p.probe = {
            path: '/v2/languages',
            list: '',
            languageCode: ['/longCode', '/code']
          })
      )
    );
    expect(result.contributes.textCheckers).toHaveLength(1);
  });
});

describe('validateManifest — i18n bundle failures', () => {
  const withI18n = (i18n: unknown) => {
    const m = validManifest();
    (m.contributes as Record<string, unknown>).i18n = i18n;
    return m;
  };

  it('rejects a bundle map that is not an object', () => {
    for (const i18n of [[], 'en', null]) {
      expect(() => validateManifest(withI18n(i18n))).toThrow(
        /i18n must be an object keyed by locale/
      );
    }
  });

  it('rejects a locale whose bundle is not a string map', () => {
    expect(() => validateManifest(withI18n({ en: [] }))).toThrow(
      /i18n\["en"\] must be a string map/
    );
  });

  it('rejects a non-string translation', () => {
    expect(() =>
      validateManifest(withI18n({ en: { 'templates.meeting.name': 3 } }))
    ).toThrow(/i18n\["en"\]\["templates.meeting.name"\] must be a string/);
  });
});

/**
 * The invariants that hold across a whole contribution list rather than
 * within one entry: it has to be a list at all, and ids inside it have to be
 * unique. A duplicate id is not cosmetic — contributions are keyed by id, so
 * the second entry silently replaces the first.
 */
describe('validateManifest — contribution lists', () => {
  /** A scripted manifest holding every permission the fixtures below need. */
  function permissive(): Record<string, unknown> {
    return validManifest({
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: [
        'notes.create',
        'nativeTools.runDeclared',
        'nativeServices.run',
        'pluginArtifacts.download',
        'textCheckers.contribute'
      ]
    });
  }

  /** One valid entry per contribution kind, to duplicate or mistype. */
  const entry: Record<string, () => Record<string, unknown>> = {
    artifacts: () => ({
      id: 'typst-compiler',
      kind: 'wasm',
      version: '0.1.0',
      url: 'https://example.com/typst.wasm',
      sha256: 'a'.repeat(64),
      fileName: 'typst.wasm'
    }),
    nativeTools: () => ({ id: 'typst', binaryName: 'typst' }),
    nativeServices: () => ({
      id: 'tinymist',
      binaryName: 'tinymist',
      args: ['preview'],
      dataUrl: 'http://127.0.0.1:{dataPort}',
      controlUrl: 'ws://127.0.0.1:{controlPort}'
    }),
    sourceLanguages: () => ({
      id: 'typst',
      provider: { type: 'host', id: 'typst' }
    }),
    noteKinds: () => ({
      id: 'document',
      labelKey: 'notes.document.label',
      render: { export: 'renderDocument' }
    }),
    noteExporters: () => ({
      id: 'pdf',
      labelKey: 'notes.document.label',
      noteKind: 'markdown',
      format: 'pdf',
      export: 'exportPdf'
    }),
    noteTemplates: () => ({
      id: 'standup',
      labelKey: 'templates.meeting.name',
      noteKind: 'markdown',
      titleTemplate: '{{title}}',
      bodyTemplate: '# {{title}}'
    }),
    settings: () => ({
      sectionId: 'general',
      titleKey: 'settings.general.title',
      settings: [
        {
          id: 'another-setting',
          labelKey: 'settings.defaultTemplate.label',
          scope: 'V',
          type: 'toggle',
          default: true
        }
      ]
    }),
    commands: () => ({
      id: 'new-meeting',
      labelKey: 'commands.newMeeting.label',
      action: { type: 'createTemplateNote', templateId: 'meeting' }
    }),
    documentation: () => ({
      file: 'docs/getting-started.md',
      titleKey: 'docs.gettingStarted.title'
    }),
    toolbar: () => ({
      id: 'compile',
      location: 'file-tree',
      labelKey: 'commands.newMeeting.label',
      icon: 'icons/compile.svg',
      action: { type: 'script', export: 'compile' }
    })
  };

  const listNames = Object.keys(entry);

  it.each(listNames)('rejects a %s block that is not an array', (name) => {
    const m = permissive();
    (m.contributes as Record<string, unknown>)[name] = { id: 'x' };
    expect(() => validateManifest(m)).toThrow(
      new RegExp(`contributes\\.${name} must be an array`)
    );
  });

  it.each(listNames)('rejects duplicate entries in %s', (name) => {
    const m = permissive();
    // `settings` de-duplicates on its section id, `documentation` on its
    // file; everything else on `id`.
    (m.contributes as Record<string, unknown>)[name] = [
      entry[name](),
      entry[name]()
    ];
    expect(() => validateManifest(m)).toThrow(/duplicate/);
  });

  /**
   * Contributing is gated on the permission that covers it, so a manifest
   * cannot quietly do more than it declared.
   */
  const gated: [string, string][] = [
    ['artifacts', 'pluginArtifacts.download'],
    ['nativeTools', 'nativeTools.runDeclared'],
    ['nativeServices', 'nativeServices.run'],
    ['textCheckers', 'textCheckers.contribute']
  ];

  it.each(gated)(
    'requires the permission that covers %s',
    (name, permission) => {
      const m = permissive();
      m.permissions = (m.permissions as string[]).filter(
        (held) => held !== permission
      );
      (m.contributes as Record<string, unknown>)[name] =
        name === 'textCheckers'
          ? [
              {
                id: 'grammar',
                kinds: ['grammar'],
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
          : [entry[name]()];
      expect(() => validateManifest(m)).toThrow(new RegExp(permission));
    }
  );
});

describe('validateManifest — top-level shape', () => {
  it('rejects a manifest that is not an object', () => {
    for (const input of [null, 'manifest', 42, undefined]) {
      expect(() => validateManifest(input)).toThrow(
        /manifest must be an object/
      );
    }
  });

  it('names the plugin as unknown when the id is not even a string', () => {
    // The loader records the failure under a plugin id, so there has to be
    // one to record it under even when the manifest supplies none.
    try {
      validateManifest({ id: 42 });
      throw new Error('expected a validation error');
    } catch (err) {
      expect(err).toBeInstanceOf(PluginValidationError);
      expect((err as PluginValidationError).pluginId).toBe('<unknown>');
    }
  });

  it('rejects a plugin icon that escapes the plugin dir', () => {
    for (const icon of ['../outside.svg', '/abs.svg', 'icons\\win.svg']) {
      expect(() => validateManifest(validManifest({ icon }))).toThrow(
        /manifest\.icon/
      );
    }
  });

  it('rejects non-array permissions', () => {
    expect(() =>
      validateManifest(validManifest({ permissions: 'notes.read' }))
    ).toThrow(/permissions must be an array/);
  });

  it('rejects a contributes block that is not an object', () => {
    expect(() =>
      validateManifest(validManifest({ contributes: 'nothing' }))
    ).toThrow(/contributes must be an object/);
  });

  it('rejects limits that are not an object', () => {
    expect(() =>
      validateManifest(
        validManifest({ runtime: 'wasm', entry: 'plugin.wasm', limits: [] })
      )
    ).toThrow(/limits must be an object/);
  });
});

describe('validateManifest — remaining entry guards', () => {
  const kind = (render: unknown, permissions: string[] = []) =>
    scripted(
      { noteKinds: [{ id: 'doc', labelKey: 'k.label', render }] },
      permissions
    );

  it('rejects a render block that is not an object', () => {
    expect(() => validateManifest(kind('renderDocument'))).toThrow(
      /render must be an object/
    );
  });

  it('rejects a non-string previewService', () => {
    expect(() =>
      validateManifest(kind({ export: 'render', previewService: 7 }))
    ).toThrow(/previewService must be a string/);
  });

  it('rejects a webview artifact list that is not an array', () => {
    expect(() =>
      validateManifest(
        kind({
          export: 'render',
          webview: { entry: 'preview.js', artifacts: 'preview-glue' }
        })
      )
    ).toThrow(/webview\.artifacts must be an array/);
  });

  it('rejects a webview artifact listed twice', () => {
    const m = scripted(
      {
        artifacts: [
          {
            id: 'preview-glue',
            kind: 'webScript',
            version: '1.0.0',
            url: 'https://example.com/preview.mjs',
            sha256: 'a'.repeat(64),
            fileName: 'preview.mjs'
          }
        ],
        noteKinds: [
          {
            id: 'doc',
            labelKey: 'k.label',
            render: {
              export: 'render',
              webview: {
                entry: 'preview.js',
                artifacts: ['preview-glue', 'preview-glue']
              }
            }
          }
        ]
      },
      ['pluginArtifacts.download']
    );
    expect(() => validateManifest(m)).toThrow(/more than once/);
  });

  it('rejects a non-string exporter requiresNativeTool', () => {
    const m = scripted(
      {
        noteExporters: [
          {
            id: 'pdf',
            labelKey: 'k.label',
            noteKind: 'markdown',
            format: 'pdf',
            export: 'exportPdf',
            requiresNativeTool: 3
          }
        ]
      },
      []
    );
    expect(() => validateManifest(m)).toThrow(
      /requiresNativeTool must be a string/
    );
  });

  it('rejects a native service binary that is a path', () => {
    const m = scripted(
      {
        nativeServices: [
          {
            id: 'tinymist',
            binaryName: '../bin/tinymist',
            args: [],
            dataUrl: 'http://127.0.0.1:{dataPort}',
            controlUrl: 'ws://127.0.0.1:{controlPort}'
          }
        ]
      },
      ['nativeServices.run']
    );
    expect(() => validateManifest(m)).toThrow(/executable basename/);
  });

  const service = (over: Record<string, unknown>) =>
    scripted(
      {
        nativeServices: [
          {
            id: 'tinymist',
            binaryName: 'tinymist',
            args: [],
            dataUrl: 'http://127.0.0.1:{dataPort}',
            controlUrl: 'ws://127.0.0.1:{controlPort}',
            ...over
          }
        ]
      },
      ['nativeServices.run']
    );

  it('rejects a previewIframe that is not an object', () => {
    expect(() =>
      validateManifest(service({ previewIframe: 'themed' }))
    ).toThrow(/previewIframe must be an object/);
  });

  it('rejects a non-string jump event', () => {
    expect(() =>
      validateManifest(service({ protocol: { jumpEvent: 42 } }))
    ).toThrow(/jumpEvent must be a string/);
  });

  it('rejects a command binding that is neither a string nor null', () => {
    const m = validManifest();
    (
      (m.contributes as Record<string, unknown>).commands as Record<
        string,
        unknown
      >[]
    )[0].defaultBinding = 42;
    expect(() => validateManifest(m)).toThrow(
      /defaultBinding must be a string or null/
    );
  });

  it('rejects duplicate settings sections', () => {
    const m = validManifest();
    const contributes = m.contributes as Record<string, unknown>;
    const section = contributes.settings as Record<string, unknown>[];
    contributes.settings = [
      section[0],
      {
        ...section[0],
        settings: [
          {
            id: 'other-setting',
            labelKey: 'settings.defaultTemplate.label',
            scope: 'V',
            type: 'toggle',
            default: false
          }
        ]
      }
    ];
    expect(() => validateManifest(m)).toThrow(/duplicate settings section id/);
  });

  it('rejects note kinds on a manifest-only runtime', () => {
    // A note kind runs a backend render export, so a declarative plugin
    // cannot have one even with the permission.
    const m = validManifest({
      permissions: ['notes.create']
    });
    (m.contributes as Record<string, unknown>).noteKinds = [
      {
        id: 'doc',
        labelKey: 'templates.meeting.name',
        render: { export: 'render' }
      }
    ];
    expect(() => validateManifest(m)).toThrow(/require a scripted runtime/);
  });
});

describe('validateManifest — toolbar button guards', () => {
  const button = (over: Record<string, unknown>) =>
    scripted(
      {
        noteKinds: [
          { id: 'doc', labelKey: 'k.label', render: { export: 'render' } }
        ],
        toolbar: [
          {
            id: 'compile',
            location: 'file-tree',
            labelKey: 'k.label',
            icon: 'icons/compile.svg',
            action: { type: 'script', export: 'compile' },
            ...over
          }
        ]
      },
      []
    );

  it('rejects a note kind on a button outside the note editor', () => {
    expect(() => validateManifest(button({ noteKind: 'doc' }))).toThrow(
      /noteKind is only valid for note-editor/
    );
  });

  it('rejects a built-in toolbar item outside the note editor', () => {
    expect(() => validateManifest(button({ toolbarItem: 'bold' }))).toThrow(
      /toolbarItem is only valid for note-editor/
    );
  });

  it('requires a label on a button that is not a built-in item', () => {
    expect(() => validateManifest(button({ labelKey: undefined }))).toThrow(
      /labelKey is required/
    );
  });

  it('requires an icon on a button that is not a built-in item', () => {
    expect(() => validateManifest(button({ icon: undefined }))).toThrow(
      /icon is required/
    );
  });

  it('rejects an action that is not an object', () => {
    for (const action of [undefined, 'script', 42]) {
      expect(() => validateManifest(button({ action }))).toThrow(
        /action must be an object/
      );
    }
  });

  it('rejects a script action with an illegal export name', () => {
    expect(() =>
      validateManifest(
        button({ action: { type: 'script', export: 'bad name' } })
      )
    ).toThrow(/backend script export name/);
  });

  const editorButton = (action: unknown) =>
    scripted(
      {
        noteKinds: [
          { id: 'doc', labelKey: 'k.label', render: { export: 'render' } }
        ],
        toolbar: [
          {
            id: 'strong',
            location: 'note-editor',
            noteKind: 'doc',
            labelKey: 'k.label',
            icon: 'icons/strong.svg',
            action
          }
        ]
      },
      []
    );

  it('rejects insertText without text', () => {
    expect(() =>
      validateManifest(editorButton({ type: 'insertText', text: 2 }))
    ).toThrow(/text must be a string/);
  });

  it('rejects a negative cursor offset', () => {
    expect(() =>
      validateManifest(
        editorButton({ type: 'insertText', text: '= ', cursorOffset: -1 })
      )
    ).toThrow(/cursorOffset must be a non-negative finite number/);
  });

  it('rejects a wrap action without both delimiters', () => {
    expect(() =>
      validateManifest(editorButton({ type: 'wrapSelection', before: '*' }))
    ).toThrow(/action\.before and .*action\.after must be strings/);
  });

  it('rejects a non-string placeholder', () => {
    expect(() =>
      validateManifest(
        editorButton({
          type: 'wrapSelection',
          before: '*',
          after: '*',
          placeholder: 1
        })
      )
    ).toThrow(/placeholder must be a string/);
  });
});

describe('manifest versioning', () => {
  it('requires a manifestVersion', () => {
    const m = validManifest();
    delete m.manifestVersion;
    expect(() => validateManifest(m)).toThrow(
      /manifestVersion must be a positive integer/
    );
  });

  it('rejects a manifest written for a newer app', () => {
    // The point of the field: a v3 manifest fails with "update the app"
    // rather than with whatever v3 field this version happens to read first.
    expect(() =>
      validateManifest(validManifest({ manifestVersion: 3 }))
    ).toThrow(/newer than this app understands/);
  });

  it('rejects a non-integer manifestVersion', () => {
    for (const bad of ['1', 1.5, 0, -1, null]) {
      expect(() =>
        validateManifest(validManifest({ manifestVersion: bad }))
      ).toThrow(/manifestVersion must be a positive integer/);
    }
  });

  it('accepts a minAppVersion this app satisfies', () => {
    expect(
      validateManifest(validManifest({ minAppVersion: '0.0.1' })).minAppVersion
    ).toBe('0.0.1');
  });

  it('rejects a minAppVersion newer than this app', () => {
    expect(() =>
      validateManifest(validManifest({ minAppVersion: '999.0.0' }))
    ).toThrow(/needs app version 999\.0\.0 or newer/);
  });

  it('rejects a malformed minAppVersion', () => {
    for (const bad of ['1', '1.2', 'v1.2.3', '1.2.3-beta']) {
      expect(() =>
        validateManifest(validManifest({ minAppVersion: bad }))
      ).toThrow(/must be a major\.minor\.patch version/);
    }
  });

  it('compares versions numerically, not lexically', () => {
    // '10' < '9' as strings; the whole point is that it does not here.
    expect(compareVersions('0.10.0', '0.9.0')).toBe(1);
    expect(compareVersions('1.0.0', '1.0.0')).toBe(0);
    expect(compareVersions('1.2.3', '1.2.4')).toBe(-1);
    expect(compareVersions('2.0.0', '10.0.0')).toBe(-1);
  });
});

describe('forward compatibility', () => {
  it('drops an unknown contribution instead of refusing the plugin', () => {
    // Additive by construction: ignoring it costs one feature of one plugin,
    // and everything else the plugin contributes still works.
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    const m = validManifest();
    (m.contributes as Record<string, unknown>).somethingFromTheFuture = [
      { id: 'x' }
    ];

    const parsed = validateManifest(m);
    expect(
      (parsed.contributes as Record<string, unknown>).somethingFromTheFuture
    ).toBeUndefined();
    expect(parsed.contributes.noteTemplates).toHaveLength(1);
    expect(warn).toHaveBeenCalledWith(
      expect.stringContaining('ignoring unknown contribution')
    );
    warn.mockRestore();
  });

  it('refuses an unknown permission rather than narrowing the grant', () => {
    // The asymmetry is deliberate. Silently dropping a permission would load
    // the plugin under a narrower grant than it was written for, and it would
    // fail later with nothing pointing back to the cause.
    expect(() =>
      validateManifest(
        validManifest({ permissions: ['notes.create', 'future.capability'] })
      )
    ).toThrow(/unknown permission "future.capability"/);
  });
});

describe('validateManifest — note events', () => {
  const event = {
    on: 'note.changed',
    export: 'noteChanged',
    noteKinds: ['ink'],
    settleMs: 5000
  };
  const watcher = (...events: unknown[]) =>
    scripted({ noteEvents: events }, ['notes.watch']);

  it('accepts a subscription and refuses what the backend refuses', () => {
    expect(validateManifest(watcher(event)).contributes.noteEvents).toEqual([
      event
    ]);
    expect(() => validateManifest(scripted({ noteEvents: [event] }))).toThrow(
      /missing the "notes.watch" permission/
    );
    for (const [bad, message] of [
      [{ ...event, on: 'note.deleted' }, /on must be "note.changed"/],
      [{ ...event, export: 'no-dash' }, /export must be a backend script/],
      [{ ...event, settleMs: 60_001 }, /settleMs must be a whole number/],
      [{ ...event, settleMs: 1.5 }, /settleMs must be a whole number/],
      [{ ...event, noteKinds: [] }, /noteKinds must list note kinds/]
    ] as const)
      expect(() => validateManifest(watcher(bad))).toThrow(message);
    expect(() => validateManifest(watcher(event, event))).toThrow(
      /duplicate note event export/
    );
    const declarative = {
      ...watcher(event),
      runtime: 'manifest-only',
      entry: undefined
    };
    expect(() => validateManifest(declarative)).toThrow(
      /require a scripted runtime/
    );
  });
});

// Mirrors `destinations_name_a_device_text_setting_without_default_and_secrets_stay_on_device`
// in manifest.rs.
describe('validateManifest — network destinations and secrets', () => {
  const withNetwork = (
    endpoint: Record<string, unknown>,
    permissions = ['network.settingOrigin'],
    secretScope = 'D'
  ) => ({
    ...scripted(
      {
        settings: [
          {
            sectionId: 's',
            titleKey: 'k.label',
            settings: [
              { id: 'endpoint', labelKey: 'k.label', ...endpoint },
              {
                id: 'key',
                labelKey: 'k.label',
                scope: secretScope,
                type: 'secret'
              }
            ]
          }
        ]
      },
      permissions
    ),
    network: { destinations: [{ setting: 'endpoint' }] }
  });
  const text = { scope: 'D', type: 'text' };

  it('accepts a device text setting without default', () => {
    expect(validateManifest(withNetwork(text)).network).toEqual({
      destinations: [{ setting: 'endpoint' }]
    });
  });

  it('refuses what the backend refuses', () => {
    for (const [manifest, message] of [
      [withNetwork(text, []), /network.settingOrigin/],
      [withNetwork({ ...text, scope: 'V' }), /scope "D"/],
      [withNetwork({ ...text, default: 'http://x' }), /without a default/],
      [withNetwork({ ...text, type: 'toggle' }), /text setting/],
      [withNetwork(text, ['network.settingOrigin'], 'V'), /secret/]
    ] as const)
      expect(() => validateManifest(manifest)).toThrow(message);
  });
});
