# Plugin manifest reference

Every field of `manifest.json`. Start with
[Writing plugins](plugin-development.md); what exports receive and return is
in the [runtime reference](plugin-api.md).

The app checks the whole manifest when a plugin is installed and at every
start. One mistake refuses the plugin, with an error naming the field, except
where this page says otherwise.

## Top-level fields

```json
{
  "manifestVersion": 2,
  "id": "com.example.word-count",
  "name": "Word count",
  "version": "1.0.0",
  "author": "Example",
  "runtime": "wasm",
  "entry": "plugin.wasm",
  "icon": "icons/plugin.svg",
  "descriptionKey": "plugin.description",
  "permissions": ["notes.read"],
  "contributes": {}
}
```

| Field             | Required | Value                                                                                                  |
| ----------------- | -------- | ------------------------------------------------------------------------------------------------------ |
| `manifestVersion` | yes      | `2`. A lower number asks the person to update the plugin, a higher one to update the app               |
| `id`              | yes      | the [plugin id](#identifiers)                                                                          |
| `name`            | yes      | the name shown in **Settings → Plugins**. Not translated                                               |
| `version`         | yes      | any non-empty text, such as `1.0.0`                                                                    |
| `runtime`         | yes      | `"wasm"` or `"manifest-only"`                                                                          |
| `entry`           | for Wasm | the component's file name, directly in the plugin folder, ending in `.wasm`. Refused for manifest-only |
| `permissions`     | yes      | a list of [permissions](#permissions), `[]` for none                                                   |
| `contributes`     | yes      | the [contributions](#contributions), `{}` for none                                                     |
| `author`          | no       | shown as "By …" under the plugin. Not translated                                                       |
| `descriptionKey`  | no       | an [i18n](#i18n) key for a one-line description shown beside the plugin                                |
| `icon`            | no       | an `.svg` path shown wherever the plugin is listed                                                     |
| `minAppVersion`   | no       | `major.minor.patch`. Older versions of the app refuse the plugin                                       |
| `limits`          | no       | `{ memoryBytes?, timeoutMs? }`, whole numbers. See [limits](plugin-api.md#limits)                      |
| `network`         | no       | where background jobs may send requests. See [network](#network)                                       |

An unknown key under `contributes` is dropped with a warning and the rest of
the plugin loads.
An unknown permission refuses the plugin. Other unknown fields are ignored,
except in `limits`, `network`, `artifacts` and `noteEvents`, where they refuse
it.

## Identifiers

| Kind            | Rule                                                                                                                               | Example                  |
| --------------- | ---------------------------------------------------------------------------------------------------------------------------------- | ------------------------ |
| plugin id       | lowercase letters and digits in at least two parts joined by `.`, each part made of groups joined by single `-`. At most 200 bytes | `com.example.word-count` |
| contribution id | lowercase letters and digits in groups joined by single `-`                                                                        | `insert-today`           |
| i18n key        | letters and digits in groups joined by a single `-`, `.` or `_`                                                                    | `toolbar.insertToday`    |
| export name     | a letter or `_`, then letters, digits or `_`                                                                                       | `insertToday`            |
| file path       | relative, `/`-separated parts that start with a letter or digit and hold letters, digits, `.`, `_`, `-`                            | `icons/plugin.svg`       |

Contribution ids must be unique within their contribution point; a sidebar
view and a tab view may share one. Setting ids must be unique across all of
the plugin's settings sections. Source language ids are the exception: 1 to
32 letters, digits, `_`, `+` or `-`, starting with a letter or digit.

A note kind with id `document` in plugin `com.example.typst` is stored on
notes as `plugin.com.example.typst.document`. Templates, exporters and
`createNote` effects use that full kind; toolbar buttons use the plain
`document`.

Paths name files in the plugin folder. Icons must be `.svg`. The app draws
them as a single-colour mask in the theme's colour, so only their shape
counts.

## Permissions

A permission names something the app does for the plugin outside the
plugin's own files. People see the list, in plain words, when they approve
the plugin. An update that asks for a new permission needs a new approval.

| Permission                 | Lets the plugin                                                                                                                       |
| -------------------------- | ------------------------------------------------------------------------------------------------------------------------------------- |
| `notes.read`               | read the title, tags, kind, folder and dates of every note outside the trash, and the folder tree. Never a note's text                |
| `notes.create`             | have the app create notes: templates, `createNote`, `createNoteFromNote` and `openOrCreateNote`                                       |
| `notes.watch`              | be called when notes change, with their id and kind. Needed for `noteEvents`                                                          |
| `noteData.read`            | read its own [data on a note](plugin-api.md#data-on-a-note-notedataread-notedatawrite)                                                |
| `noteData.write`           | store and delete it. The data syncs with the note                                                                                     |
| `pluginStorage.read`       | read its own storage folder                                                                                                           |
| `pluginStorage.write`      | write its own storage folder                                                                                                          |
| `nativeTools.runDeclared`  | run the programs in `nativeTools`                                                                                                     |
| `nativeServices.run`       | run the programs in `nativeServices` as local preview servers                                                                         |
| `pluginArtifacts.download` | have the app download the files in `artifacts`                                                                                        |
| `textCheckers.contribute`  | have the app send the text of notes being edited to the checking service in `textCheckers`                                            |
| `network.settingOrigin`    | send job requests to the server a person enters in one of its settings                                                                |
| `ink.read`                 | read the pages of the handwritten note a note event or job is about                                                                   |
| `ink.writeRecognizedText`  | store text read from those pages, as this device's [handwriting recognizer](plugin-api.md#handwriting-inkread-inkwriterecognizedtext) |

## Contributions

`contributes` holds lists, one per contribution point. In the tables below, a
field is required unless it says optional. Points that call an export need
`"runtime": "wasm"`, and some need a permission:

| Point                                         | Needs Wasm           | Needs permission           |
| --------------------------------------------- | -------------------- | -------------------------- |
| [`i18n`](#i18n)                               |                      |                            |
| [`settings`](#settings)                       |                      |                            |
| [`documentation`](#documentation)             |                      |                            |
| [`commands`](#commands)                       | for `script` actions |                            |
| [`toolbar`](#toolbar)                         | for `script` actions |                            |
| [`noteTemplates`](#notetemplates)             | for `render`         |                            |
| [`noteKinds`](#notekinds)                     | yes                  |                            |
| [`noteExporters`](#noteexporters)             | yes                  |                            |
| [`sidebarViews`, `tabViews`](plugin-views.md) | yes                  |                            |
| [`noteEvents`](#noteevents)                   | yes                  | `notes.watch`              |
| [`sourceLanguages`](#sourcelanguages)         |                      |                            |
| [`markdownExtensions`](#markdownextensions)   |                      |                            |
| [`textCheckers`](#textcheckers)               |                      | `textCheckers.contribute`  |
| [`nativeTools`](#nativetools)                 |                      | `nativeTools.runDeclared`  |
| [`nativeServices`](#nativeservices)           |                      | `nativeServices.run`       |
| [`artifacts`](#artifacts)                     |                      | `pluginArtifacts.download` |

Some fields need a permission of their own: a toolbar button's `visibleWhen`
needs `notes.read`, and a manifest without it is refused. A template without
`notes.create` is listed but fails when used.

`labelKey`, `titleKey` and `descriptionKey` fields name strings in
[`i18n`](#i18n). The app does not check that the key exists. A missing label
shows as `plugins.<pluginId>.<key>`, and a missing description shows nothing.

### i18n

```json
"i18n": {
  "en": { "plugin.description": "Counts words.", "toolbar.count": "Count words" },
  "de": { "plugin.description": "Zählt Wörter.", "toolbar.count": "Wörter zählen" }
}
```

Strings by language, then by key. `en` is required whenever `i18n` is
present; other languages fall back to it. The app currently shows English and
German.

Strings may include the built-in date [placeholders](#placeholders) (`date`,
`time`, `datetime`, `now`, with optional offsets, formats and filters),
formatted in the app's language, such as `{{date:YYYY/MM-MMM}}`. Other
`{{…}}` sequences stay as written; prefix a date placeholder with a backslash
(`\{{date}}`) to show it literally.

### settings

Sections under the plugin in **Settings → Plugins**. Each has a `sectionId`
(a contribution id), a `titleKey` for its heading and a non-empty list of
`settings`:

```json
"settings": [{
  "sectionId": "general",
  "titleKey": "settings.general",
  "settings": [
    { "id": "folder", "type": "folder", "scope": "V", "labelKey": "settings.folder" },
    { "id": "style", "type": "select", "scope": "D", "labelKey": "settings.style",
      "options": ["short", "long"], "default": "short",
      "optionLabelKeys": { "short": "settings.style.short", "long": "settings.style.long" } }
  ]
}]
```

| Field                | Value                                                                                               |
| -------------------- | --------------------------------------------------------------------------------------------------- |
| `id`                 | a contribution id; the key in `ctx.settings`                                                        |
| `type`               | see below                                                                                           |
| `scope`              | `"V"` keeps a value per vault, `"D"` one value for the whole device                                 |
| `labelKey`           | the label                                                                                           |
| `descriptionKey`     | optional help text under it                                                                         |
| `default`            | optional starting value, which `ctx.settings` shows until the person changes it                     |
| `options`            | for `select` and `radio`: the values, at least one                                                  |
| `optionLabelKeys`    | optional, for `select` and `radio`: `{ value: i18nKey }` to label values                            |
| `min`, `max`, `step` | optional, for `number` and `slider`                                                                 |
| `docs`               | optional: a file of [`documentation`](#documentation). The setting gets a **Learn more** link to it |

| `type`             | Control and value                                                                                                                                                                                                                                                                     |
| ------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `toggle`           | a switch; `true` or `false`                                                                                                                                                                                                                                                           |
| `text`             | a text field; a string                                                                                                                                                                                                                                                                |
| `number`, `slider` | a number                                                                                                                                                                                                                                                                              |
| `select`, `radio`  | one of `options`                                                                                                                                                                                                                                                                      |
| `color`            | a colour picker; a colour as text                                                                                                                                                                                                                                                     |
| `folder`           | a folder picker; a folder id. It clears when the folder is put in the trash. It can name a folder this device does not have right now, such as one in a share it lost for a while                                                                                                     |
| `note`             | a note picker; a note id. It clears when the note is put in the trash or deleted. It can name a note this device does not have right now                                                                                                                                              |
| `tag`              | a tag picker; a tag                                                                                                                                                                                                                                                                   |
| `secret`           | a masked field for a key or token. Needs `"scope": "D"`. Exports see `true` when it is set, never the value; only a [job request header](plugin-api.md#background-jobs-and-http) or a [text checker](#textcheckers) uses it. Backups leave it out, and removing the plugin deletes it |

Settings do not sync between devices. A device setting is shared by every
vault on the device.

A `toggle` with id `open-on-create` and `"scope": "D"` controls whether a note
created from one of the plugin's templates, or by its `createNoteFromNote`
effect, opens. Without it, the note opens.

### documentation

```json
"documentation": [
  { "file": "docs/getting-started.md" },
  { "file": "docs/reference.md" }
]
```

Markdown files shown, in this order, behind the plugin's **View documentation**
button in **Settings → Plugins**. Each file's first `# ` heading is its title in the
navigation. For German, the app shows `docs/getting-started.de.md` when it
exists, and the English file otherwise. Name other languages the same way.

### commands

Entries in the command palette that people can also bind to a key in
**Settings → Hotkeys**:

```json
"commands": [
  { "id": "count", "labelKey": "command.count", "defaultBinding": "mod+alt+w",
    "action": { "type": "script", "export": "countWords" } },
  { "id": "new-meeting", "labelKey": "command.newMeeting",
    "action": { "type": "createTemplateNote", "templateId": "meeting" } }
]
```

`defaultBinding` is optional; `mod` is Ctrl, or Cmd on macOS. A `script`
action runs the export and performs the [effect](plugin-api.md#effects) it
returns. `createTemplateNote` creates a note from one of the plugin's
[`noteTemplates`](#notetemplates) at the top of the vault.

### toolbar

Buttons in a toolbar of the app. A `file-tree` button goes into the
**More actions** menu above the file tree, where people can move it onto the
toolbar. It also appears in the file tree's right-click menu for creating
notes. The app calls its export while it builds that menu, so an export of a
file-tree button must not write files or queue jobs before it is clicked.

```json
"toolbar": [{
  "id": "new-from-template",
  "location": "file-tree",
  "labelKey": "toolbar.newFromTemplate",
  "icon": "icons/templates.svg",
  "opensMenu": true,
  "visibleWhen": { "type": "hasMatchingNotes", "folderSetting": "template-folder", "tagSetting": "template-tag" },
  "action": { "type": "script", "export": "newFromTemplate" }
}]
```

| Field         | Value                                                                                                                                                                               |
| ------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `location`    | `"file-tree"`: the toolbar above the file tree. `"note-editor"`: the editor toolbar of one of the plugin's note kinds                                                               |
| `noteKind`    | for `note-editor` only, and required there: the plugin's own note kind, by its plain id                                                                                             |
| `labelKey`    | the tooltip, and the text in a menu. Required unless `toolbarItem` is set, and wins over its label                                                                                  |
| `icon`        | an `.svg`. Required unless `toolbarItem` is set                                                                                                                                     |
| `toolbarItem` | `note-editor` only: borrow a built-in button's icon and label. One of `bold`, `italic`, `p`, `h1` to `h6`, `ordered`, `bullet`, `task`, `image`, `code`, `table`, `math`, `mermaid` |
| `opensMenu`   | `true` when the export returns `openMenu`. In the **More actions** menu the button then shows as a submenu, and hovering it calls the export. Needs a `script` action               |
| `visibleWhen` | `file-tree` only: hide the button until a note matches. See below                                                                                                                   |
| `action`      | what a click does                                                                                                                                                                   |

`action` is one of:

- `{ "type": "script", "export": "…" }`: runs the export and performs the
  [effect](plugin-api.md#effects) it returns.
- `{ "type": "insertText", "text": "…", "cursorOffset": 3 }`: `note-editor`
  only. Replaces the selection with `text`, then puts the cursor
  `cursorOffset` characters into it, counted as JavaScript counts string
  length. Without `cursorOffset` the cursor goes to the end.
- `{ "type": "wrapSelection", "before": "*", "after": "*", "placeholder": "strong" }`:
  `note-editor` only. Wraps the selection, or inserts and selects
  `placeholder` when nothing is selected.

The two text actions need no Wasm. The Typst plugin's bold button is:

```json
{
  "id": "strong",
  "location": "note-editor",
  "noteKind": "document",
  "toolbarItem": "bold",
  "action": {
    "type": "wrapSelection",
    "before": "*",
    "after": "*",
    "placeholder": "strong"
  }
}
```

`visibleWhen` is `{ "type": "hasMatchingNotes", "folderSetting"?, "tagSetting"? }`
with at least one of the two. They name the plugin's own `folder` and `tag`
settings. The button shows while a note outside the trash is in that folder,
or a folder inside it, or has that tag, and stays hidden while both settings
are empty. A note of a kind whose plugin is turned off doesn't count. It needs
`notes.read`. The app decides without calling the plugin, and a hidden button
keeps its place.

### noteTemplates

Templates people create notes from, in the toolbar and right-click menu of the
file tree and in the command palette. A template is how people get a new note of a plugin's
[note kind](#notekinds). Creating a note from one
needs `notes.create`; without it, the template is listed but fails.

```json
"noteTemplates": [{
  "id": "meeting",
  "labelKey": "template.meeting",
  "noteKind": "markdown",
  "titleTemplate": "Meeting {{date}}",
  "bodyTemplate": "# {{title}}\n\nAttendees: {{attendees}}\n",
  "variables": [{ "id": "attendees", "labelKey": "template.attendees", "type": "text", "default": "" }]
}]
```

| Field            | Value                                                                                                                        |
| ---------------- | ---------------------------------------------------------------------------------------------------------------------------- |
| `noteKind`       | `"markdown"` or one of the plugin's note kinds, by its full kind                                                             |
| `titleTemplate`  | the title, with placeholders. Required without `render`                                                                      |
| `bodyTemplate`   | the text, with placeholders. Required without `render`; may be empty                                                         |
| `variables`      | optional values for placeholders: `{ id, labelKey, type, default?, options?, required? }`, `type` `text`, `date` or `select` |
| `render`         | optional export that computes the note instead. See [Exports](plugin-api.md#exports)                                         |
| `descriptionKey` | optional; the command palette's search matches it                                                                            |

A template's `titleTemplate` and `bodyTemplate` cannot read settings and are
not translated; a `render` export can do both, from its context. The app does
not ask for variable values. Each variable takes its `default`,
and a `required` one whose default is missing or empty makes the template
fail. A `render` export gets no variable values, only the typed name.
When the person types a name for the new note, it replaces the rendered
title.

#### Placeholders

A placeholder is `{{name+offset:format|filter}}`, written without spaces
between the parts. Only the name is required.

- A variable's `id`, or `title` (in the body) for the final title.
- `date`, `time`, and `datetime` or `now`, formatted `YYYY-MM-DD`, `HH:mm`
  and `YYYY-MM-DD HH:mm`.
- `uuid` for a new random id.
- An offset shifts a date: `{{date+7d}}`, `{{date-1M}}`, `{{date+1w-1d}}`, in
  units `y`, `M`, `w`, `d`, `h`, `m`, `s`.
- `:format` uses moment.js tokens (`YYYY`, `YY`, `MMMM`, `MMM`, `MM`, `M`,
  `DD`, `D`, `dddd`, `ddd`, `HH`, `H`, `hh`, `h`, `mm`, `m`, `ss`, `s`, `A`,
  `a`), with `[text]` for literal text: `{{date:dddd, D MMMM}}`. Month and
  day names follow the app's language.
- Filters apply in order: `upper`, `lower`, `trim`, `capitalize`, `slug`:
  `{{title|slug}}`.

A variable named like a built-in wins over it. An unknown name renders empty.
A variable id that ends like an offset, such as `item-2d`, is read as one.

### noteKinds

A kind of note the plugin owns. Its notes are text that the plugin renders as
a preview beside the editor. A note kind has no create entry of its own. Add
a [`noteTemplates`](#notetemplates) entry with its full kind so people can
make one, or create notes with the `createNote` effect.

```json
"noteKinds": [{
  "id": "diagram",
  "labelKey": "kind.diagram",
  "icon": "icons/diagram.svg",
  "render": { "export": "renderDiagram", "previewMime": "image/svg+xml", "debounceMs": 300 }
}]
```

| Field                 | Value                                                                                             |
| --------------------- | ------------------------------------------------------------------------------------------------- |
| `labelKey`            | the kind's name, in search's type filter and the note's details                                   |
| `icon`                | optional `.svg` shown for these notes in the file tree, search and lists                          |
| `sourceLanguage`      | optional id of a [`sourceLanguages`](#sourcelanguages) entry, for highlighting and spell checking |
| `viewModeLabelKeys`   | optional names for the editor's view modes: `{ "wysiwyg"?, "source"?, "split"? }` to i18n keys    |
| `viewModePreviewIcon` | optional icon of the preview mode: `"default"` or `"bookText"`                                    |
| `render`              | how the preview is made                                                                           |

`render` holds:

| Field                | Value                                                                                                                                                                |
| -------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `export`             | required. The export that returns the [preview](plugin-api.md#previews)                                                                                              |
| `previewMime`        | optional: `text/html`, `image/svg+xml`, `text/markdown`, `text/plain` or `application/pdf`. Used when the result names no `mime`                                     |
| `debounceMs`         | optional: how long the text must stay unchanged before the preview updates. Default 250                                                                              |
| `requiresNativeTool` | optional: a [`nativeTools`](#nativetools) id. When the program is missing, the editor shows only the text and never calls `export`                                   |
| `previewService`     | optional: a [`nativeServices`](#nativeservices) id. When its program is installed, the preview comes from it instead of `export`, whatever `requiresNativeTool` says |
| `webview`            | optional: render in a frame with JavaScript instead of `export`. See below                                                                                           |

#### Webview previews

Some renderers only exist as JavaScript. With
`"webview": { "entry": "preview.mjs", "allowEval": false, "artifacts": ["engine"] }`
the app loads that module into a sandboxed frame and renders every preview
with it. `export` must still name an export, but the preview does not call it.
Exporters run in Wasm and cannot use the module.

The module must be one self-contained file. The app loads it from memory, so
it cannot import other files of the plugin. It exports `render`:

```js
export async function render(input, { artifacts, root }) {
  // input: { noteId, noteKind, body, sourceLanguage }
  // artifacts: { [id]: { id, kind, fileName, bytes, url } }
  // root: the element the preview is drawn in
  return { preview: { mime: 'image/svg+xml', text: svg }, diagnostics: [] };
}
```

The module receives no settings. It is loaded once per open note, and `render`
runs after the text stops changing, as `export` would. The app downloads the
listed artifacts the first time the preview opens; load a `webScript` with
`await import(artifacts.engine.url)` and a `wasm` artifact from its `bytes`.

The app replaces what is in `root` with the returned `text`, as HTML for
`text/html` and `image/svg+xml` and as plain text otherwise. Returning `null`
empties `root`, so return the output rather than drawing into `root`.
Scripts and event handlers in that HTML do not run.

The frame allows no network access, cannot leave its page and cannot reach
the app. Load larger files, such as a Wasm engine, as
[`artifacts`](#artifacts): each listed id arrives in `artifacts` with its
bytes and a `blob:` URL. `allowEval: true` permits `eval`, which some
generated Wasm glue code needs.

Where a webview preview runs:

- Linux desktop app: the preview runs as described here.
- Windows and macOS desktop apps, Android and the browser version: the
  preview pane shows "This preview is not supported on this device yet."
  The text editor works as usual.

### noteExporters

Export formats in a note's **Export** menu.

```json
"noteExporters": [{
  "id": "pdf", "labelKey": "export.pdf", "noteKind": "plugin.com.example.typst.document",
  "format": "pdf", "export": "exportDocument", "requiresNativeTool": "typst"
}]
```

`noteKind` is a built-in kind (`markdown`, `freeform` for drawing canvases,
`ink` for handwritten notes, `pdf`, `kanban`) or one of the plugin's own, by
its full kind. `format` is `pdf`, `png`, `svg`, `typ`, `md`, `html`, `csv`,
`xlsx`, `docx`, `json` or `zip`. `labelKey` is the menu entry. With
`requiresNativeTool`, the app checks the program before it calls the export.
The export returns a [file](plugin-api.md#exports-to-a-file).

### noteEvents

```json
"noteEvents": [
  { "on": "note.changed", "export": "noteChanged", "noteKinds": ["ink"], "settleMs": 5000 }
]
```

Calls `export` once a note has not changed for `settleMs` milliseconds (0 to
60,000, default 0). `on` is always `note.changed`. `noteKinds` limits it to
some kinds, using the stored kind (`markdown`, `ink`,
`plugin.<pluginId>.<kind>`, …); leave it out for all. Each export can serve
one entry. Needs `notes.watch`. How events arrive is in the
[runtime reference](plugin-api.md#note-events).

### network

A top-level field, not a contribution. It names the setting that holds the
server a plugin's [jobs](plugin-api.md#background-jobs-and-http) may send
requests to:

```json
"permissions": ["network.settingOrigin"],
"network": { "destinations": [{ "setting": "endpoint" }] }
```

The setting must be a `text` setting with `"scope": "D"` and no `default`, so
the person enters the server themselves. Only the first destination counts.

### sourceLanguages

Syntax highlighting and spell checking for a note kind's text editor.

```json
"sourceLanguages": [{
  "id": "typst", "aliases": ["typ"],
  "provider": { "type": "host", "id": "typst" },
  "diagnostics": { "syntax": "typst" }
}]
```

A plugin picks highlighting the app has; it cannot add its own. `provider` is
required, and the only one is `typst`, so a language described with a
`grammar` below still gets Typst's colours. A note kind opts in by naming the
language's `id` or one of its `aliases` in `sourceLanguage`.

Without `diagnostics`, the language is not spell checked. With it, give
exactly one of:

- `"syntax"`: a language the app can parse, `markdown`, `plain` or `typst`.
  Prefer it where one fits.
- `"grammar"`: a description of a language the app does not know, so the
  checker can skip what is not prose.

```json
"diagnostics": {
  "grammar": {
    "lineComments": ["%"],
    "blockComments": [["\\begin{comment}", "\\end{comment}"]],
    "verbatim": [["\\begin{verbatim}", "\\end{verbatim}"]],
    "math": [["$$", "$$"], ["$", "$"]],
    "escape": "\\",
    "indentation": false,
    "addresses": true,
    "ignorePatterns": ["(\\\\[a-zA-Z]+)\\{"]
  }
}
```

All fields are optional.

- `lineComments` run to the end of the line. `blockComments`, `verbatim` and
  `math` are `[open, close]` pairs. The checker skips all of them. Delimiters
  are literal text, at most 32 characters, with at most 24 per list. Spans do
  not nest, the longest opener wins, and a span without its closer runs to
  the end of the text.
- `escape` is one character that makes the next one literal. Openers are
  matched before it, so LaTeX's `\begin` still works.
- `indentation: true` ignores leading spaces, for languages where they mean
  something. Leave it off so that a doubled space is still reported.
- `addresses` skips URLs and email addresses. Default `true`.
- `ignorePatterns` are regular expressions for what to skip. Without capture
  groups the whole match is skipped; with groups only the groups are, so
  `(\\[a-zA-Z]+)\{` skips `\textbf` and checks its argument. At most 16
  patterns of 200 characters. Backreferences are refused. The app sets the
  flags (`gd`, plus `u` where the pattern allows it). There is no `m` flag, so
  `^` and `$` match only at the start and end of the whole text.

Patterns run with a time limit. When a grammar's patterns run over it, the
app turns them off for the rest of the session and keeps using the
delimiters. **Settings → Plugins** shows why.

### markdownExtensions

```json
"markdownExtensions": [{ "provider": { "type": "host", "id": "callouts" } }]
```

Turns on Markdown syntax the app has while the plugin is on. The only one is
`callouts`, which draws `> [!note]` blockquotes as callouts.

### nativeTools

```json
"nativeTools": [{ "id": "typst", "binaryName": "typst", "descriptionKey": "tool.typst" }]
```

Programs the plugin may run with
[`nativeTools.run`](plugin-api.md#programs-nativetoolsrundeclared).
`binaryName` is a bare program name found on the `PATH`, optionally ending in
`.exe`; never a path. **Settings → Plugins** shows whether each program was
found. Needs `nativeTools.runDeclared`.

### nativeServices

A program the app runs as a local server while a note is open, and shows in
the note's preview. The Typst plugin uses it for `tinymist preview`, where a
click in the preview moves the cursor in the text. Needs `nativeServices.run`.

```json
"nativeServices": [{
  "id": "tinymist",
  "binaryName": "tinymist",
  "args": ["preview", "--data-plane-host", "127.0.0.1:{dataPort}",
           "--control-plane-host", "127.0.0.1:{controlPort}",
           "--partial-rendering", "{setting:partial-rendering}", "{input}"],
  "dataUrl": "http://127.0.0.1:{dataPort}",
  "controlUrl": "ws://127.0.0.1:{controlPort}",
  "inputExtension": "typ",
  "protocol": { "jumpEvent": "editorScrollTo" },
  "previewIframe": { "mode": "themed", "css": "preview.css" }
}]
```

| Field                | Value                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| -------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `binaryName`         | a program on the `PATH`, as for `nativeTools`                                                                                                                                                                                                                                                                                                                                                                                                        |
| `args`               | the arguments. `{dataPort}` and `{controlPort}` are free ports the app picks, `{input}` the path of a file holding the note's text, `{setting:<id>}` a plugin setting's value                                                                                                                                                                                                                                                                        |
| `dataUrl`            | the page the preview loads: `http://127.0.0.1:{dataPort}` or `http://localhost:{dataPort}`, optionally with a path                                                                                                                                                                                                                                                                                                                                   |
| `controlUrl`         | the server's WebSocket: `ws://127.0.0.1:{controlPort}` or `ws://localhost:{controlPort}`                                                                                                                                                                                                                                                                                                                                                             |
| `inputExtension`     | optional extension of the `{input}` file                                                                                                                                                                                                                                                                                                                                                                                                             |
| `protocol.jumpEvent` | optional: the `event` value of the control message `{ event, filepath, start: [line, column] }` that moves the editor's cursor, counted from 0                                                                                                                                                                                                                                                                                                       |
| `previewIframe`      | optional: `{ "mode": "direct" }` loads `dataUrl` as it is. `{ "mode": "themed", "css"?, "socketRewritePort"? }` loads it through the app, which adds the theme's colours as `--ms-preview-background`, `--ms-preview-foreground`, `--ms-preview-gutter` and `--ms-preview-scrollbar`, then your `.css` file (at most 64 KiB). `socketRewritePort` names a port the program's page hard-codes for its socket, which the app then sends to the program |
| `descriptionKey`     | optional description in **Settings → Plugins**                                                                                                                                                                                                                                                                                                                                                                                                       |

A `{setting:<id>}` value keeps only ASCII letters, digits and `. _ - : +`, at
most 64 characters, without a leading `-`. Nothing runs through a shell.

The app writes the note's text to the `{input}` file as it changes, and stops
the program when the note closes. When the program is missing, the note kind
falls back to its `render.export`.

### artifacts

Files the app downloads for a [webview preview](#webview-previews), such as a
Wasm engine you do not want to ship in the plugin.

```json
"artifacts": [{
  "id": "engine", "kind": "wasm", "version": "0.13.1",
  "url": "https://example.com/engine.wasm",
  "sha256": "<64 lowercase hex characters>",
  "fileName": "engine.wasm", "sizeBytes": 12345678
}]
```

`kind` is `wasm`, `webScript` or `data`. `url` must be HTTPS. The app checks
the download against `sha256`, and `sizeBytes` if given, and again every time
it reads the file; a mismatch is refused. A file is at most 512 MiB. Needs `pluginArtifacts.download`.

### textCheckers

A spelling, grammar or style service, described as data. The app sends the
text and shows the findings; the plugin never sees the text. A server on plain
HTTP or the local network works. While a checker does spelling, it replaces
the app's own dictionary.

```json
"textCheckers": [{
  "id": "grammar",
  "kinds": ["grammar", "style", "spelling"],
  "labelKey": "checker.label",
  "endpointSetting": "endpoint",
  "apiKeySetting": "api-key",
  "usernameSetting": "username",
  "spellingSetting": "spelling",
  "spellingCategories": ["TYPOS"],
  "disabledCategories": [],
  "defaultKind": "grammar",
  "categoryKinds": { "TYPOS": "spelling", "STYLE": "style" },
  "protocol": { … }
}]
```

| Field                | Value                                                                                                      |
| -------------------- | ---------------------------------------------------------------------------------------------------------- |
| `kinds`              | what it can report: `spelling`, `grammar`, `style`                                                         |
| `labelKey`           | optional name of the checker in **Settings → Plugins**                                                     |
| `endpointSetting`    | the setting holding the server's URL. Nothing is checked until it is filled in                             |
| `apiKeySetting`      | optional `secret` setting with an API key                                                                  |
| `usernameSetting`    | optional setting with an account name. The key and the name are sent only when both are set                |
| `spellingSetting`    | optional `toggle` setting: whether it checks spelling. Without it, it does whenever `kinds` has `spelling` |
| `spellingCategories` | the service's categories to turn off while it does not check spelling                                      |
| `disabledCategories` | the service's categories to turn off always                                                                |
| `categoryKinds`      | the service's categories, as `matches.category` reads them, mapped to `spelling`, `grammar` or `style`     |
| `defaultKind`        | the kind of any other category. Default `grammar`                                                          |
| `protocol`           | how to talk to the service, see below                                                                      |

#### Protocol

```json
"protocol": {
  "trimEndpointSuffix": "/v2",
  "check": {
    "path": "/v2/check",
    "encoding": "form",
    "fields": {
      "text": "text", "language": "language", "apiKey": "apiKey", "username": "username",
      "preferredVariants": "preferredVariants", "disabledCategories": "disabledCategories"
    },
    "staticFields": { "level": "picky" }
  },
  "matches": {
    "list": "/matches", "offset": "/offset", "length": "/length", "message": "/message",
    "replacements": "/replacements", "replacementValue": "/value", "category": "/rule/category/id"
  },
  "detection": { "code": "/language/detectedLanguage/code" },
  "probe": { "path": "/v2/languages", "list": "", "languageCode": ["/longCode", "/code"] }
}
```

- `trimEndpointSuffix` is cut from the end of the URL people enter before a
  path is added, so a URL copied with its `/v2` does not become `/v2/v2/check`.
- `check` is the request: `path` is added to the URL, `encoding` is `form` or
  `json`. `fields` names the request field for each value the app sends; only
  `text` is required, and a value without a field is not sent.
  `preferredVariants` is sent only when the language is detected
  automatically, and `disabledCategories` as one comma-separated string.
  `staticFields` are sent as they are with every request.
- `matches` locates the findings with JSON Pointers (RFC 6901). `list` points
  into the response; the rest point into each finding. Give `length` or `end`,
  not both. `offset` counts UTF-16 code units of the text sent. `category`
  reads the finding's category for `categoryKinds`. `replacements` is
  optional; add `replacementValue` when each replacement is an object rather
  than a string. A finding whose offset, length or message cannot be read is
  dropped.
- `detection` is optional. With it, when the service detects a language the
  person does not write in, the app asks again, naming the language.
  `detection.confidence` is accepted and ignored.
- `probe` is optional: a request that lists the server's languages, used by
  the **Check** button. Without it, the button sends the word `test` to the
  check path, never note text. `list` is a pointer to the list, `""` for the whole
  response, and `languageCode` the pointers tried in order for each entry's
  language.

A service whose answer cannot be described with pointers, such as XML or one
that needs two requests, cannot be added this way.
