import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  AVAILABLE_LANGUAGES,
  i18n,
  setLanguage,
  tDescription,
  tLabel,
  tUi,
  tUiCount,
  tUiFormat,
  tValue
} from './i18n.svelte';
import en from './i18n/en.json';

afterEach(() => setLanguage('en'));

describe('AVAILABLE_LANGUAGES', () => {
  it('includes the bundled english and german packs', () => {
    expect(AVAILABLE_LANGUAGES).toContain('en');
    expect(AVAILABLE_LANGUAGES).toContain('de');
  });
});

describe('setLanguage', () => {
  it('switches to a known language', () => {
    setLanguage('de');
    expect(i18n.language).toBe('de');
    expect(i18n.bundle.language).toBeTruthy();
  });

  it('sets the document language', () => {
    setLanguage('de');
    expect(document.documentElement.lang).toBe('de');
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    setLanguage('xx');
    expect(document.documentElement.lang).toBe('en');
    warn.mockRestore();
  });

  it('falls back to english for an unknown code', () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    setLanguage('xx');
    expect(i18n.language).toBe('en');
    warn.mockRestore();
  });
});

describe('lookups', () => {
  it('tLabel falls back to the id when the key is unknown', () => {
    expect(tLabel('settings', 'totally.unknown.id')).toBe('totally.unknown.id');
  });

  it('tValue falls back to the raw value when unknown', () => {
    expect(tValue('some.setting', 'rawValue')).toBe('rawValue');
  });

  it('tUi falls back to the key when unknown', () => {
    expect(tUi('nonexistent.ui.key' as never)).toBe('nonexistent.ui.key');
  });

  it('tDescription is undefined for an unknown id', () => {
    expect(tDescription('categories', 'no.such.category')).toBeUndefined();
  });

  it('tDescription prefers the text for the current platform', () => {
    const entry = en.settings['general.trayIcon'];
    const agent = vi.spyOn(navigator, 'userAgent', 'get');
    agent.mockReturnValue('Mozilla/5.0 (Windows NT 10.0; Win64; x64)');
    expect(tDescription('settings', 'general.trayIcon')).toBe(
      entry['description:windows']
    );
    agent.mockReturnValue('Mozilla/5.0 (X11; Linux x86_64)');
    expect(tDescription('settings', 'general.trayIcon')).toBe(
      entry['description:linux']
    );
    agent.mockReturnValue('Mozilla/5.0 (Linux; Android 14)');
    expect(tDescription('settings', 'general.trayIcon')).toBe(
      entry.description
    );
    agent.mockRestore();
  });

  it('tDescription has browser text only outside the native app', () => {
    const entry = en.settings['language.spellcheck.enabled'];
    expect(tDescription('settings', 'language.spellcheck.enabled')).toBe(
      entry['description:browser']
    );
    vi.stubGlobal('__TAURI_INTERNALS__', {});
    try {
      expect(tDescription('settings', 'language.spellcheck.enabled')).toBe(
        entry.description
      );
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

describe('variants', () => {
  it('tUi prefers the key for the current platform', () => {
    const agent = vi.spyOn(navigator, 'userAgent', 'get');
    try {
      agent.mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 14_0)');
      expect(tUi('hotkeys.placeholder')).toBe(
        en.ui['hotkeys.placeholder:macos']
      );
      agent.mockReturnValue('Mozilla/5.0 (X11; Linux x86_64)');
      expect(tUi('hotkeys.placeholder')).toBe(en.ui['hotkeys.placeholder']);
    } finally {
      agent.mockRestore();
    }
  });

  it('tries browser, then the OS, then mobile', () => {
    const ui: Record<string, string> = {
      k: 'base',
      'k:browser': 'browser',
      'k:android': 'android',
      'k:mobile': 'mobile'
    };
    i18n.bundle = { ...en, ui } as typeof i18n.bundle;
    const agent = vi.spyOn(navigator, 'userAgent', 'get');
    agent.mockReturnValue('Mozilla/5.0 (Linux; Android 14)');
    try {
      expect(tUi('k' as never)).toBe('browser');
      vi.stubGlobal('__TAURI_INTERNALS__', {});
      expect(tUi('k' as never)).toBe('android');
      delete ui['k:android'];
      i18n.bundle = { ...en, ui: { ...ui } } as typeof i18n.bundle;
      expect(tUi('k' as never)).toBe('mobile');
    } finally {
      vi.unstubAllGlobals();
      agent.mockRestore();
    }
  });
});

describe('tUiFormat', () => {
  it('fills every placeholder from the vars', () => {
    expect(tUiFormat('fileTree.menu.batch.delete', { count: 3 })).toBe(
      'Delete 3 items'
    );
    expect(tUiFormat('mobile.moveTo.target', { name: 'Work' })).toBe(
      'Move to Work'
    );
  });

  it('replaces repeated occurrences of the same placeholder', () => {
    expect(tUiFormat('{name} / {name}' as never, { name: '$&' })).toBe(
      '$& / $&'
    );
  });

  it('uses the active language', () => {
    setLanguage('de');
    expect(tUiFormat('fileTree.menu.batch.delete', { count: 3 })).toBe(
      '3 Elemente löschen'
    );
  });

  // The values are user text. A plain-string replacement would expand
  // these patterns instead of inserting them.
  it('inserts replacement patterns in a value literally', () => {
    expect(tUiFormat('mobile.moveTo.target', { name: 'Costs $& $1 $$' })).toBe(
      'Move to Costs $& $1 $$'
    );
  });

  it('leaves a placeholder with no matching var as written', () => {
    expect(tUiFormat('mobile.moveTo.target', {})).toBe('Move to {name}');
  });

  it('falls back to the key when it is unknown', () => {
    expect(tUiFormat('nonexistent.ui.key' as never, { count: 1 })).toBe(
      'nonexistent.ui.key'
    );
  });
});

describe('tUiCount', () => {
  it('picks the form for the count and fills it in', () => {
    expect(tUiCount('metadata.content.wordCount', 1)).toBe('1 word');
    expect(tUiCount('metadata.content.wordCount', 0)).toBe('0 words');
    expect(
      tUiCount('sharing.access.revokeLinks.message', 2, { name: 'ada' })
    ).toMatch(/^This folder has 2 open invite links\. ada can't/);
  });

  it('writes numbers the way the language does, and strings as given', () => {
    expect(tUiCount('metadata.content.wordCount', 12345)).toBe('12,345 words');
    setLanguage('de');
    expect(tUiCount('metadata.content.wordCount', 12345)).toBe('12.345 Wörter');
    expect(tUiFormat('mobile.moveTo.target', { name: '12345' })).toContain(
      '12345'
    );
  });

  it("uses the language's own forms, then its other form", () => {
    i18n.language = 'pl';
    i18n.bundle = {
      ...en,
      ui: {
        'metadata.content.wordCount.one': '{count} słowo',
        'metadata.content.wordCount.few': '{count} słowa',
        'metadata.content.wordCount.other': '{count} słów'
      }
    } as typeof i18n.bundle;
    expect(tUiCount('metadata.content.wordCount', 1)).toBe('1 słowo');
    expect(tUiCount('metadata.content.wordCount', 3)).toBe('3 słowa');
    expect(tUiCount('metadata.content.wordCount', 5)).toBe('5 słów');
    expect(tUiCount('metadata.attachments', 1)).toBe('1 file');
  });
});

describe('lazy locale loading', () => {
  it('loads a non-English locale on demand when not preloaded', async () => {
    const g = globalThis as Record<string, unknown>;
    const saved = g.__MINDSTREAM_TEST_I18N__;
    delete g.__MINDSTREAM_TEST_I18N__;
    vi.resetModules();
    try {
      const mod = await import('./i18n.svelte');
      mod.setLanguage('de');
      expect(mod.i18n.language).toBe('de');
      await vi.dynamicImportSettled();
      expect(mod.tUiFormat('fileTree.menu.batch.delete', { count: 3 })).toBe(
        '3 Elemente löschen'
      );
    } finally {
      g.__MINDSTREAM_TEST_I18N__ = saved;
      vi.resetModules();
    }
  });
});
