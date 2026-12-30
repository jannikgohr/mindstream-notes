import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

// The aggregator reads from the hotkeys barrel, the plugin layers, and i18n.
// Mock all of them so the test exercises the palette's *assembly* logic
// (which commands are included, how templates fan out) without dragging in the
// real hotkey manager / plugin registry / DOM.
const h = vi.hoisted(() => ({
  commands: [] as ({ id: string; scope: string } & (
    | { labelKey: string }
    | { label: () => string }
  ))[],
  templates: [] as {
    kind: 'plugin' | 'user';
    label: string;
    description?: string;
    pluginId?: string;
    templateId?: string;
    noteId?: string;
    noteKind?: string;
  }[],
  active: null as { kind: string; noteId?: string } | null,
  emitCommand: vi.fn(),
  insertMarkdown: vi.fn(),
  runTemplateEntry: vi.fn(),
  renderTemplateEntryBody: vi.fn(),
  bringAssets: vi.fn(),
  save: vi.fn(),
  steps: [] as string[],
  canInsert: true,
  pushToast: vi.fn()
}));

vi.mock('$lib/hotkeys', () => ({
  allHotkeyCommands: () => h.commands,
  isGlobalShortcutOnlyCommand: (c: string | { id: string }) =>
    (typeof c === 'string' ? c : c.id) === 'global.showApp',
  getBinding: (id: string) => (id === 'global.openSettings' ? 'mod+,' : null),
  displayBinding: (b: string | null) => (b ? b.toUpperCase() : null),
  emitCommand: h.emitCommand,
  activeEditor: () => h.active,
  insertMarkdownIntoActiveNote: h.insertMarkdown,
  canInsertMarkdownInto: () => h.canInsert,
  commandLabel: (c: (typeof h.commands)[number]) =>
    'label' in c ? c.label() : c.labelKey
}));

vi.mock('$lib/plugins/menu', () => ({
  templateMenuEntries: () => h.templates,
  runTemplateEntry: h.runTemplateEntry,
  renderTemplateEntryBody: h.renderTemplateEntryBody
}));

vi.mock('$lib/editor/suspend-flush', () => ({ flushEditorSavesOnce: h.save }));

vi.mock('$lib/api/assets', () => ({ bringInsertedAssets: h.bringAssets }));

vi.mock('$lib/components/toast.svelte', () => ({ pushToast: h.pushToast }));

vi.mock('$lib/settings/i18n.svelte', () => ({
  tUi: (key: string) => {
    if (key === 'commandPalette.template.newNote')
      return 'New note from {name}';
    if (key === 'commandPalette.template.insert')
      return 'Insert {name} into note';
    return key; // app-command labels resolve to their labelKey here
  }
}));

import { paletteCommands } from './commands';

beforeEach(() => {
  h.commands = [];
  h.templates = [];
  h.active = null;
  h.emitCommand.mockReset();
  h.insertMarkdown.mockReset();
  h.runTemplateEntry.mockReset();
  h.renderTemplateEntryBody.mockReset();
  h.bringAssets.mockReset();
  h.steps = [];
  h.canInsert = true;
});
afterEach(() => vi.clearAllMocks());

describe('application commands', () => {
  beforeEach(() => {
    h.commands = [
      {
        id: 'global.openSettings',
        scope: 'global',
        labelKey: 'hotkeys.command.global.openSettings'
      },
      { id: 'global.showApp', scope: 'global', labelKey: 'x' },
      { id: 'global.openCommandPalette', scope: 'global', labelKey: 'x' },
      {
        id: 'editor.markdown.bold',
        scope: 'editor',
        labelKey: 'x'
      },
      {
        id: 'plugin.demo.hello',
        scope: 'global',
        label: () => 'Plugin: plugin.demo.hello'
      }
    ];
  });

  it('includes global built-in and plugin commands', () => {
    const ids = paletteCommands().map((c) => c.id);
    expect(ids).toContain('global.openSettings');
    expect(ids).toContain('plugin.demo.hello');
  });

  it('excludes the global-shortcut-only command and the palette opener', () => {
    const ids = paletteCommands().map((c) => c.id);
    expect(ids).not.toContain('global.showApp');
    expect(ids).not.toContain('global.openCommandPalette');
  });

  it('excludes editor-scope commands', () => {
    const ids = paletteCommands().map((c) => c.id);
    expect(ids).not.toContain('editor.markdown.bold');
  });

  it('labels commands and shows the bound hint', () => {
    const cmds = paletteCommands();
    const plugin = cmds.find((c) => c.id === 'plugin.demo.hello');
    const settings = cmds.find((c) => c.id === 'global.openSettings');
    expect(plugin?.label).toBe('Plugin: plugin.demo.hello');
    expect(settings?.hint).toBe('MOD+,');
    expect(cmds.find((c) => c.id === 'plugin.demo.hello')?.hint).toBeNull();
  });

  it('run() dispatches the command through the bus', () => {
    const settings = paletteCommands().find(
      (c) => c.id === 'global.openSettings'
    );
    settings?.run();
    expect(h.emitCommand).toHaveBeenCalledWith(
      expect.objectContaining({ id: 'global.openSettings' })
    );
  });
});

describe('template commands', () => {
  beforeEach(() => {
    h.templates = [
      { kind: 'user', noteId: 'n1', noteKind: 'markdown', label: 'Daily' },
      {
        kind: 'plugin',
        pluginId: 'com.x',
        templateId: 'meeting',
        label: 'Meeting'
      }
    ];
  });

  it('offers a "new note" action for every template, insert only when a markdown editor is active', () => {
    h.active = null;
    let ids = paletteCommands().map((c) => c.id);
    expect(ids).toContain('template.new.user:n1');
    expect(ids).toContain('template.new.com.x:meeting');
    expect(ids).not.toContain('template.insert.user:n1');

    h.active = { kind: 'markdown', noteId: 'n1' };
    ids = paletteCommands().map((c) => c.id);
    expect(ids).toContain('template.insert.user:n1');
    expect(ids).toContain('template.insert.com.x:meeting');
  });

  it('offers insert only for templates with a text', () => {
    h.active = { kind: 'markdown', noteId: 'n1' };
    h.templates = [
      'markdown',
      'kanban',
      'plugin.com.x.doc',
      'freeform',
      'ink',
      'pdf'
    ].map((noteKind) => ({
      kind: 'user',
      noteId: noteKind,
      noteKind,
      label: noteKind
    }));
    const ids = paletteCommands().map((c) => c.id);
    expect(ids.filter((id) => id.startsWith('template.insert.'))).toEqual([
      'template.insert.user:markdown',
      'template.insert.user:kanban',
      'template.insert.user:plugin.com.x.doc'
    ]);
    expect(ids).toContain('template.new.user:pdf');
  });

  it('does not offer insert when the active editor is not markdown', () => {
    h.active = { kind: 'ink', noteId: 'n1' };
    const ids = paletteCommands().map((c) => c.id);
    expect(ids.some((id) => id.startsWith('template.insert.'))).toBe(false);
  });

  it('interpolates the template name into the localized labels', () => {
    h.active = { kind: 'markdown', noteId: 'n1' };
    const cmds = paletteCommands();
    expect(cmds.find((c) => c.id === 'template.new.user:n1')?.label).toBe(
      'New note from Daily'
    );
    expect(cmds.find((c) => c.id === 'template.insert.user:n1')?.label).toBe(
      'Insert Daily into note'
    );
  });

  it('"new note" run() delegates to runTemplateEntry with no parent', () => {
    const cmd = paletteCommands().find((c) => c.id === 'template.new.user:n1');
    cmd?.run();
    expect(h.runTemplateEntry).toHaveBeenCalledWith(
      expect.objectContaining({ kind: 'user', noteId: 'n1' }),
      null
    );
  });

  it('"insert" run() renders the body and inserts it into the note that was active', async () => {
    h.active = { kind: 'markdown', noteId: 'n1' };
    h.renderTemplateEntryBody.mockResolvedValue('BODY');
    const cmd = paletteCommands().find(
      (c) => c.id === 'template.insert.user:n1'
    );
    cmd?.run();
    await vi.waitFor(() =>
      expect(h.insertMarkdown).toHaveBeenCalledWith('BODY', 'n1')
    );
  });

  describe('"insert" run() of a user template', () => {
    const insert = async () => {
      const insert = paletteCommands().find(
        (c) => c.id === 'template.insert.user:n1'
      );
      await insert?.run();
    };
    beforeEach(() => {
      h.active = { kind: 'markdown', noteId: 'open' };
      h.renderTemplateEntryBody.mockResolvedValue('BODY');
      h.insertMarkdown.mockImplementation(() => {
        h.steps.push('insert');
        return true;
      });
      h.save.mockImplementation(async () => void h.steps.push('save'));
      h.bringAssets.mockImplementation(async (...args) => {
        h.steps.push(`bring ${args}`);
        return false;
      });
    });

    it('brings its pictures before the text', async () => {
      await insert();
      expect(h.steps).toEqual(['bring open,n1,BODY', 'insert']);
    });

    it('asks again for one that may arrive before the note is saved', async () => {
      h.bringAssets.mockImplementationOnce(async () => {
        h.steps.push('waits');
        return true;
      });
      await insert();
      expect(h.steps).toEqual([
        'waits',
        'insert',
        'save',
        'bring open,n1,BODY'
      ]);
    });

    it('brings nothing into a note that takes no text', async () => {
      h.canInsert = false;
      await insert();
      expect(h.steps).toEqual([]);
    });
  });

  it('"insert" run() shows a template that fails to render', async () => {
    h.active = { kind: 'markdown', noteId: 'n1' };
    h.renderTemplateEntryBody.mockRejectedValue(new Error('out of range'));
    const cmd = paletteCommands().find(
      (c) => c.id === 'template.insert.user:n1'
    );
    await cmd?.run();
    expect(h.insertMarkdown).not.toHaveBeenCalled();
    expect(h.pushToast).toHaveBeenCalledWith('out of range', {
      variant: 'error'
    });
  });
});
