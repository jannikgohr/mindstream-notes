# Translations

The app's strings live in `src/lib/settings/i18n/<language>.json`, one file per
language, with English as the reference. Rust reads the same files for native
menus and dialogs. A core plugin keeps its strings in its manifest, under
`contributes.i18n`.

## Adding a string or a language

Add every new key to every bundle. `tUi`, `tUiFormat` and `tUiCount` only accept
keys that `en.json` has, so a typo or a removed key fails `pnpm check`. A key
built from parts, such as `` `editor.mode.${mode}` ``, is checked through the
types of its parts. Cast only when the parts come from outside the app, such as
a plugin's permission names.

`pnpm lint:i18n` runs before each commit that touches a bundle, and in CI. It
checks that every language has every key, the same `{placeholders}` and no keys
English lacks. It also checks the core plugins' manifests and the keys Rust asks
for. A translation that matches the English text fails until
`src-tauri/scripts/i18n-identical.json` lists it, for words such as "Sync" that
stay the same in German. Remove the entry when either text changes; the lint
reports entries that no longer apply.

A new language needs its JSON file, its code in the `language.code` options in
`src/lib/settings/schema.json`, and its name as `language.code.<code>` under
`values` in every bundle. The app loads a bundle the first time it is chosen.

## Plurals

A string that depends on a count has one key per plural form, such as
`metadata.attachments.one` and `metadata.attachments.other`, and is read with
`tUiCount('metadata.attachments', count)`. The form comes from the language's
plural rules (`Intl.PluralRules`), not from `count === 1`. The lint asks each
language for exactly the forms its rules have: Polish adds `few` and `many`,
Japanese keeps only `other`. A form a language lacks falls back to its `other`,
never to English.

`tUiFormat` and `tUiCount` write a number in the language's own form, `12,345`
or `12.345`. Pass a string for a number that has to stay as it is.

## Text for one platform

A key with a `:variant` suffix replaces the plain key where the variant applies:
`hotkeys.placeholder:macos` replaces `hotkeys.placeholder` on macOS. The same
works for a setting's `label` or `description`, as `description:browser`.
Variants are tried in this order, and the first one present wins:

1. `demo`: the web demo
2. `browser`: any browser tab, the installed web app included
3. the operating system: `windows`, `macos`, `linux`, `freebsd`, `android`,
   `ios`
4. `mobile`: Android and iOS, also in a browser

Use a variant when the same thing needs other words, such as "tap" for "click".
When the app does something else on that platform, use a separate key and
choose it in code. Rust honours only the operating-system variants and
`mobile`. Plugin strings have no variants.

## Third-party interfaces

Excalidraw and the svar Kanban widget bring their own strings. The drawing
canvas gets the app's language through `langCode`, the Kanban board through
`KanbanLocale`. svar reads its words once when it mounts, so the board remounts
when the language changes. A language they lack shows their English.
