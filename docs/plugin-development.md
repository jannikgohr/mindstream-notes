# Writing plugins

A plugin is a folder with a `manifest.json` and the files it names. There are
two kinds:

- A manifest-only plugin is data. It can add settings, note templates,
  commands that create notes from them, documentation, a text checker or a
  Markdown extension the app already has. It needs no SDK: write
  `manifest.json` with `"runtime": "manifest-only"` and no `entry`, put the
  files it names beside it, and install the folder.
- A Wasm plugin also ships a WebAssembly component, `plugin.wasm`. The app
  calls it to compute things: a toolbar menu, a note preview, an export, a
  sidebar view. The component runs in a sandbox with no file, network or
  process access of its own. It asks the app for what it needs through host
  calls, most of them behind a permission. It never changes a note's text. It
  returns an effect, such as "create this note", and the app performs it.

Only the desktop app installs plugins. Android and the browser version run
only the plugins that come with the app.

The details are in the reference pages:

- [Manifest reference](plugin-manifest.md): every field, contribution and
  permission
- [Runtime reference](plugin-api.md): what each export receives and returns,
  effects, host calls, note events, background jobs and limits
- [Views](plugin-views.md): sidebar and tab views drawn from data
- [Batching host calls](plugin-batch-api.md): an experimental interface most
  plugins don't need

## Getting started

You need Node.js 22.11 or later and a clone of this repository. The SDK is not
on npm yet, so you pack it from the clone. From the repository root:

```sh
mkdir -p ~/mindstream-sdk
npm pack ./plugin-sdk/typescript --pack-destination ~/mindstream-sdk
```

Then create a project anywhere else. Pass the tarball's absolute path twice,
once to run the SDK's command line and once as the dependency the project
records:

```sh
SDK=~/mindstream-sdk/mindstream-plugin-sdk-0.1.0.tgz
npm exec --yes --package "$SDK" -- \
  mindstream-plugin create my-plugin --id com.example.my-plugin --sdk "$SDK"
cd my-plugin
npm install
npm test        # builds dist/package, then runs test/ against it
```

`create` also takes `--name` for the display name; it defaults to the folder
name. To install the plugin, click
**Install or update from folder…** in **Settings → Plugins**, pick
`dist/package` and choose **Approve in this vault**. The starter adds
**Insert today's date** to the **More actions** menu above the file tree. Open
a note and choose it.

The project holds:

| File              | What it is                                                        |
| ----------------- | ----------------------------------------------------------------- |
| `manifest.json`   | what the plugin adds to the app and which permissions it asks for |
| `src/main.ts`     | the plugin's code                                                 |
| `test/`           | tests that run the built component in Node                        |
| `docs/`, `icons/` | files the manifest names                                          |
| `package.json`    | the scripts below and the SDK dependency                          |

The starter's whole plugin is this:

```ts
import { clock, definePlugin } from '@mindstream/plugin-sdk';
import type { Context, Effect } from '@mindstream/plugin-sdk';

function insertToday(ctx: Context): Effect {
  const today = clock.today('dddd, D MMMM YYYY', 0, ctx.locale);
  return { effect: 'insertMarkdown', markdown: today };
}

export const invoke = definePlugin({ insertToday });
```

and its manifest wires a button to the `insertToday` export:

```json
{
  "manifestVersion": 2,
  "id": "com.example.my-plugin",
  "name": "my-plugin",
  "version": "0.1.0",
  "runtime": "wasm",
  "entry": "plugin.wasm",
  "descriptionKey": "plugin.description",
  "icon": "icons/plugin.svg",
  "permissions": [],
  "contributes": {
    "documentation": [{ "file": "docs/getting-started.md" }],
    "toolbar": [
      {
        "id": "insert-today",
        "location": "file-tree",
        "labelKey": "toolbar.insertToday",
        "icon": "icons/plugin.svg",
        "action": { "type": "script", "export": "insertToday" }
      }
    ],
    "i18n": {
      "en": {
        "plugin.description": "Inserts today's date into the open note.",
        "toolbar.insertToday": "Insert today's date"
      }
    }
  }
}
```

Change the `id` in `manifest.json` to one you own before you share the plugin.
The app tells plugins apart by it.

## How a call works

1. Something in the app triggers a contribution: a click on a toolbar button,
   a command, a note that needs a preview.
2. The app calls the export the manifest names for it, with one JSON object.
   It holds the plugin's settings and some context, plus whatever the call is
   about, such as the note's text for a preview.
3. The export returns a JSON value. For a button or a command that is an
   effect, which the app checks and performs. For a preview it is the
   rendered output.

Each key you pass to `definePlugin` is an export name. An export runs
synchronously, and returning a promise is an error. Each call starts a fresh
instance of the component, so module-level variables do not survive between
calls. Keep state in the plugin's storage, or return it from a view.

Anything an export throws ends the call. Where the error shows depends on the
caller, and for toolbar buttons and commands it shows nowhere; see
[Exports](plugin-api.md#exports). Test exports with [`loadPlugin`](#testing),
where errors surface.

Strings the plugin returns, such as toast messages, menu labels and preview
warnings, are shown as they are. Only [views](plugin-views.md#text) can name
strings from the manifest's `i18n`. Pick the language from `ctx.locale`
yourself.

## Permissions

A plugin lists in `permissions` everything it needs the app to do outside the
plugin's own files, such as reading note titles or running a program. People
see that list when they approve the plugin. A host call without its permission
throws `HostError` with `kind` `denied`. A manifest that uses a contribution or
field without the permission it needs is refused at install, except that a
template without `notes.create` is listed and fails when used. The
[permission table](plugin-manifest.md#permissions) lists them all.

## Building, testing and debugging

| Command             | Does                                                                       |
| ------------------- | -------------------------------------------------------------------------- |
| `npm run build`     | bundles `src/main.ts` into `dist/plugin.wasm` and assembles `dist/package` |
| `npm run check`     | checks `dist/package` for mistakes the app would refuse                    |
| `npm run typecheck` | runs TypeScript                                                            |
| `npm test`          | builds, then runs `test/` with Node's test runner                          |

`package` copies the manifest, the component and the files the manifest
names, with their translated siblings such as `*.de.md`, into `dist/package`.
It misses the icons of sidebar and tab views and their actions, and icons a
view names while it runs. `package` empties `dist/package` first, so copy
those after every build, for example with a `cp` at the end of the `build`
script in `package.json`. `check` covers the manifest version, permissions,
referenced files, the component's imports and its export names. The app checks
the rest of the manifest when you install the folder, and refuses it with an
error naming the field. A manifest-only plugin has no offline check; install
it to find mistakes.

### What runs inside a plugin

Your code can import other modules and npm packages that run in plain
JavaScript. Node and browser APIs (`fs`, `fetch`, the DOM, `TextEncoder`) do
not exist, and neither does `Intl`: format dates with `clock`, and choose
plural forms yourself. `atob` and `btoa` exist.

`Date.now()`, `Math.random()`, `crypto.getRandomValues()` and `console` work
and ask the app, but not while modules load. Call them inside an export. A
`Date` is in UTC; use `clock` for local time.

The SDK's types are listed with [the exports](plugin-api.md#exports) they
belong to.

### Testing

`@mindstream/plugin-sdk/testing` runs the built component in Node against an
in-memory app. The starter's test:

```js
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { loadPlugin } from '@mindstream/plugin-sdk/testing';

test('inserts today in the window locale', async () => {
  const plugin = await loadPlugin('dist/package/plugin.wasm', {
    now: '2026-07-25T10:00:00Z',
    timeZone: 'UTC'
  });
  assert.deepEqual(await plugin.call('insertToday', { locale: 'de' }), {
    effect: 'insertMarkdown',
    markdown: 'Samstag, 25 Juli 2026'
  });
});
```

`loadPlugin` reads only the component, not the manifest: grant permissions,
settings and tools through its options. Settings defaults from the manifest
are not applied.

| Option          | Models                                                                                                                                                                                         |
| --------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `permissions`   | the granted permissions. Leave it out and none is granted                                                                                                                                      |
| `settings`      | `ctx.settings`, as `{ settingId: value }`. Give a `secret` setting as `true`                                                                                                                   |
| `notes`         | note metadata for `notes.*`: `[{ id, title, tags?, kind?, folderId?, folderPath?, created?, modified? }]`                                                                                      |
| `folders`       | `ctx.folders`, `[{ id, name, parentId }]`. Calls see it only with `notes.read`                                                                                                                 |
| `storage`       | the plugin's files, a `Map` of path to text                                                                                                                                                    |
| `dataDirectory` | `false` models a device where the plugin has no storage folder                                                                                                                                 |
| `tools`         | programs by `nativeTools` id: a function `({ args, stdin, timeoutMs }) => ({ statusCode, stdout, stderr })`, or `null` for one that is not installed. A tool not listed counts as not declared |
| `noteData`      | the note a call is about: `{ noteId, editable?, entries? }`, `entries` a `Map` of key to JSON text                                                                                             |
| `noteIndex`     | data on every note for `noteData.find`: `[{ note, key, value }]`, `note` an id and `value` JSON text                                                                                           |
| `ink`           | the handwritten note a call is about: `{ noteId, pageId?, editable?, activeRecognizer?, pages, png? }`                                                                                         |
| `now`           | a fixed clock for `ctx.now` and `clock`. The real one when left out                                                                                                                            |
| `timeZone`      | `'UTC'` to work out local time in UTC instead of Node's time zone                                                                                                                              |
| `locale`        | `ctx.locale` for every call                                                                                                                                                                    |

`plugin.call(exportName, input)` runs one export and returns its result.
`input` is merged into the context; `settings`, `folders` and `now` from the
options win over it, as in the app, and `locale` and `activeNoteId` in `input`
win over the options. A failing export rejects with `PluginCallError`, which
the testing module exports; its `message` is the export's error. `await plugin.exports()` lists the export names,
sorted.

Storage survives between calls, as it does in the app. After calls:

- `plugin.storage` is the `Map` of files.
- `plugin.noteData` is a `Map` of key to JSON text for the `noteData` note.
- `plugin.logs` is `[{ level, message }]`.
- `plugin.effects.jobs` lists every job queued so far, as
  `{ dedupeKey, payload, prepare, continuation, note?, page? }` with `payload`
  parsed. `plugin.effects.texts` lists the ink text stored.

The harness does not run queued jobs. Call the job's exports yourself, such as
`plugin.call('prepareRequest', { payload: { pageId: 'p1' } })`, with the input
the [app would pass](plugin-api.md#background-jobs-and-http).

### Trying it in the app

After each build, install `dist/package` again with **Install or update from
folder…**. A changed plugin that is unsigned has to be approved again every
time. To skip that, [sign](#signing-your-plugin) every development build, after
`npm run build`, with a key of its own.

The app writes plugin log lines, from `log()` and `console`, to its log file,
prefixed with `[plugin <id>]`. Installed versions of the app drop `debug`
lines. A call writes at most 200 lines of 8 KiB. Each run of the app starts a
new file in its log folder, which **Settings → About → Open log folder** opens:

| System  | Folder                                                |
| ------- | ----------------------------------------------------- |
| Linux   | `~/.local/share/com.jannikgohr.mindstream-notes/logs` |
| macOS   | `~/Library/Logs/com.jannikgohr.mindstream-notes`      |
| Windows | `%LOCALAPPDATA%\com.jannikgohr.mindstream-notes\logs` |

## Rust

The core plugins that run code are written in Rust. You need Rust with
`rustup` and Node.js. From the repository root:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-tools --locked
node plugin-sdk/rust/create.mjs ~/rust-hello
cd ~/rust-hello
node build.mjs       # writes dist/: manifest.json, hello.svg, plugin.wasm
```

Install `dist` like any other plugin folder. The project copies the interface
definitions into `wit/`, and `wit-bindgen` turns them into Rust:

```rust
wit_bindgen::generate!({ path: "wit", world: "mindstream:plugin/plugin" });

struct Hello;

impl Guest for Hello {
    fn invoke(export: String, input: String) -> Result<String, String> {
        match export.as_str() {
            "$exports" => Ok(r#"["hello"]"#.into()),
            "hello" => Ok(r#"{"effect":"toast","message":"Hello"}"#.into()),
            _ => Err(format!("unknown export {export}")),
        }
    }
}

export!(Hello);
```

`invoke` gets the export name and the input as JSON text, and returns the
result as JSON text, or an error message. Answer `$exports` with the list of
export names, which `check` uses. To check a Rust build, run the TypeScript
SDK's `mindstream-plugin check dist`. Host calls are functions under
`mindstream::plugin::<interface>`, such as `mindstream::plugin::notes::all()`.
The `.wit` files in `wit/` define every one, and the
[runtime reference](plugin-api.md#host-calls) describes them.

`build.mjs` copies only `manifest.json` and `hello.svg` into `dist`. Add any
other file your manifest names to its list.

Do not add WASI or other imports. The app refuses a component that imports
anything but the `mindstream:plugin` interfaces.

## Other languages

Any language that can build a WebAssembly component for the
[`mindstream:plugin` world](../plugin-sdk/wit/world.wit) works. The component
must export `invoke(export: string, input: string) -> result<string, string>`
and import nothing else. A plain Wasm module, a WASI program or code that
expects browser or Node APIs cannot be installed as it is.

## Signing your plugin

Sign a plugin before you give it to anyone. Without a signature, every update
you publish stops the plugin for each person until they approve it again.
With one, an update signed with the same key installs without asking, unless
it asks for new permissions.

The signing script needs only Node.js:

```sh
curl -fLO https://raw.githubusercontent.com/jannikgohr/mindstream-notes/v0.5.1/src-tauri/scripts/sign-plugin.mjs

# the first time: make a key and sign with it
node sign-plugin.mjs dist/package --generate ../my-key.pem
# every later release: sign with the same key
node sign-plugin.mjs dist/package --key ../my-key.pem
```

It writes `signature.json` into the folder. The signature covers every file in
it, so sign after the last change and keep the key outside the folder. Keep
the key secret. If you lose it, everyone has to approve your next release by
hand.

To share the plugin, hand out the signed folder, for example as a zip file.
People unpack it and install the folder.
