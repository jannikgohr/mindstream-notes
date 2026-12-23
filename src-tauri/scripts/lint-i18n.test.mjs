import { test } from 'node:test';
import assert from 'node:assert/strict';
import { checkVariants, compareBundles, rustUiKeys } from './lint-i18n.mjs';

test('reports missing and additional nested keys', () => {
  assert.deepEqual(compareBundles({ a: { b: 'Hello' } }, { c: 'Hallo' }), [
    'a.b: missing translation',
    'c: extra translation'
  ]);
});
test('accepts reordered placeholders, rejects missing, renamed and duplicated ones', () => {
  assert.deepEqual(
    compareBundles({ a: '{name} has {count}' }, { a: '{count} hat {name}' }),
    []
  );
  for (const text of [
    '{name} hat',
    '{other} hat {count}',
    '{name} {name} {count}'
  ]) {
    assert.deepEqual(compareBundles({ a: '{name} has {count}' }, { a: text }), [
      'a: placeholder mismatch'
    ]);
  }
});
test('requires exact reviewed text for untranslated values', () => {
  assert.deepEqual(
    compareBundles({ a: 'Sync' }, { a: 'Sync' }, { a: 'Sync' }),
    []
  );
  assert.deepEqual(
    compareBundles({ a: 'Changed' }, { a: 'Changed' }, { a: 'Sync' }),
    ['a: identical text needs review', 'a: stale identical-text entry']
  );
  assert.deepEqual(compareBundles({ a: 'Hello' }, { a: 'Hello' }), [
    'a: identical text needs review'
  ]);
  assert.deepEqual(
    compareBundles({ a: 'Hallo' }, { a: 'Moin' }, { a: 'Hallo', gone: 'X' }),
    ['a: stale identical-text entry', 'gone: stale identical-text entry']
  );
});
test('rejects non-string values', () => {
  assert.deepEqual(compareBundles({ a: 'Hello' }, { a: 12 }), [
    'a: translation values must be strings'
  ]);
});
test('checks variant suffixes, their base key and placeholders', () => {
  assert.deepEqual(
    checkVariants({
      ui: { a: '{n} items', 'a:macos': '{n} things' },
      settings: { s: { description: 'x', 'description:browser': 'y' } }
    }),
    []
  );
  assert.deepEqual(
    checkVariants({
      a: '{n} items',
      'a:mac': 'x',
      'b:mobile': 'y',
      'a:mobile': 'no count'
    }),
    [
      'a:mac: unknown variant "mac"',
      'b:mobile: variant without a base key',
      'a:mobile: placeholders differ from a'
    ]
  );
});
test('finds the ui keys Rust asks for', () => {
  assert.deepEqual(
    rustUiKeys(`
      quit: i18n::t_ui(code, "nativeMenu.app.quit"),
      .message(native_text(app.handle(), "nativeDialog.unresponsive"))
      native_text(
          app,
          "nativeDialog.recovery.setAside",
      )
      t_ui("en", "data.importNotes.kind.joplin-raw")
      fn t_ui(language_code: &str, key: &str) -> String {
          let pair = ("a", "not.a.key");
    `),
    [
      'nativeMenu.app.quit',
      'nativeDialog.unresponsive',
      'nativeDialog.recovery.setAside',
      'data.importNotes.kind.joplin-raw'
    ]
  );
});
test('asks for the plural forms of the language', () => {
  const reference = { n: { one: '1 note', other: '{count} notes' } };
  assert.deepEqual(
    compareBundles(
      reference,
      {
        n: { one: '1 notatka', few: '{count} notatki', many: '{count} notatek' }
      },
      {},
      'pl'
    ),
    ['n.other: missing translation']
  );
  assert.deepEqual(
    compareBundles(
      reference,
      { n: { other: '{count} ノート', one: 'x' } },
      {},
      'ja'
    ),
    ['n.one: extra translation']
  );
  assert.deepEqual(
    compareBundles(
      reference,
      { n: { one: '1 Notiz', other: 'Notizen' } },
      {},
      'de'
    ),
    ['n.other: placeholder mismatch']
  );
});
