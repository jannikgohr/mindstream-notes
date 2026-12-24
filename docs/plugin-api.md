# Plugin runtime reference

What a Wasm plugin's exports receive and return, and the host calls they can
make. Start with [Writing plugins](plugin-development.md) for setup; the
manifest side is in the [manifest reference](plugin-manifest.md).

Names are the TypeScript SDK's, imported from `@mindstream/plugin-sdk`. Rust
and other languages call the same functions through the
[WIT interfaces](../plugin-sdk/wit/), in kebab case: `notes.countByDay` is
`count-by-day` in `notes.wit`. There, values travel as JSON text where the
SDK parses them for you.

## Exports

The manifest names an export wherever the app should call the plugin. In
TypeScript, `definePlugin` turns an object of functions into the component's
entry point, which must be exported as `invoke`:

```ts
export const invoke = definePlugin({ insertToday, renderDiagram });
```

Each function gets the call's input as a parsed object and returns a value
that can be turned into JSON. `definePlugin` also answers the `$exports` probe
that `check` uses. The app calls an export with one JSON object, the
[context](#the-context) plus the fields below, and expects the matching
result. The SDK's types are named in brackets.

| Called by                                                                  | Extra input                                                                                         | Must return                                                             |
| -------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------- |
| a toolbar button or command with `"type": "script"` (`Context` → `Effect`) | nothing                                                                                             | an [effect](#effects)                                                   |
| a note template's `render`                                                 | `variables`: `{ title }` when the person typed a name for the note, else `{}`                       | `{ title, body }`                                                       |
| a note kind's `render.export` (`RenderInput` → `RenderResult`)             | `noteId`, `noteKind`, `body` (the note's text), `sourceLanguage`                                    | a [preview](#previews)                                                  |
| a note exporter's `export` (`ExportInput` → `ExportResult`)                | `noteId`, `noteKind`, `title`, `body`, `format`, and `page` for [paged exports](#exports-to-a-file) | a [file](#exports-to-a-file)                                            |
| a note event                                                               | `noteId`, `kind` (the note's kind), `revision`                                                      | anything, such as `null`; the app ignores it                            |
| a job's `prepare`                                                          | `payload`, parsed                                                                                   | `null` or `{ request, context }`, see [jobs](#background-jobs-and-http) |
| a job's continuation                                                       | `payload`, `context`, and `response` or `error`                                                     | anything; the app ignores it                                            |
| a view's `render`                                                          | `state`                                                                                             | `{ view, state? }`, see [views](plugin-views.md)                        |
| a view's `onEvent`                                                         | `state`, `event`, `value`                                                                           | `{ state?, effect? }`                                                   |

An export fails when it throws, or returns an error from `invoke`. The message
is cut to 2,000 characters. Where it shows depends on the caller:

- A toolbar button or command whose export fails, or returns something that
  is not an effect, does nothing visible. The app does not write the error to
  its log file either, so reproduce it in a
  [test](plugin-development.md#testing). If the effect itself fails, such as
  `createNote` without `notes.create`, a command or menu item shows an error
  toast.
- A view shows the message above its last drawing.
- A note kind's renderer shows it over the preview, and a note exporter in an
  error toast.
- A note event or job export that fails is not called again for that change
  or job. A note event whose jobs did not fit the queue is the exception; see
  [jobs](#background-jobs-and-http). Requests that fail on the network are retried, as
  [jobs](#background-jobs-and-http) describes. **Background work** in the
  plugin's settings lists the last 100 failed jobs. The first job that fails
  after a person changes the plugin's settings also shows a toast, so a
  mistyped URL gets noticed.

### The context

| Field          | Holds                                                                                                                             |
| -------------- | --------------------------------------------------------------------------------------------------------------------------------- |
| `settings`     | the plugin's settings for this vault, by setting id, defaults filled in. A setting with neither a value nor a default is left out |
| `folders`      | every folder, `[{ id, name, parentId }]`. Empty without `notes.read`                                                              |
| `now`          | the current time in UTC, RFC 3339                                                                                                 |
| `locale`       | the app's language, such as `en` or `de`                                                                                          |
| `activeNoteId` | the note on screen, or `null`                                                                                                     |

Every export gets `settings`, `folders` and `now`, filled in by the app so no
caller can fake them. `locale` and `activeNoteId` come only with calls a
window makes: buttons, commands, templates and views. Previews, exporters,
note events and jobs don't get them. A `secret` setting shows as `true` when it
is set, never its value.

### Previews

A note kind's renderer returns one of:

- `{ preview: { mime, text }, diagnostics? }` for text output. `mime` is
  `text/html`, `image/svg+xml`, `text/markdown` or `text/plain`. Without
  `mime`, the note kind's `previewMime` applies, else `text/plain`.
- `{ preview: { mime: "application/pdf", dataBase64 }, diagnostics? }` for a
  PDF, which the app shows with its PDF viewer.
- `{ sourceOnly: true }` when the renderer cannot run, for example because a
  program it needs is missing. The editor then shows the text without a
  preview.

The preview frame runs no scripts and has a white background with the
browser's default styles. HTML may be a fragment and may carry its own
`<style>`. SVG is put in the page as it is. `text/markdown` and `text/plain`
show as plain text, not rendered.

`diagnostics` is a list of `{ severity, message }`, `severity` being `info`
(the default), `warning` or `error`, shown as lines under the preview.

The app calls the renderer again once the text has stopped changing for the
note kind's `debounceMs`. Each call is a fresh call: render from `body` alone.

### Exports to a file

A note exporter returns
`{ file: { mime, dataBase64, suggestedName? }, diagnostics? }`, or `text` in
place of `dataBase64` for a text format. The app writes `text` as UTF-8, and
it may be empty. `suggestedName` defaults to the note's title; the app makes
it safe as a file name and adds the extension. To fail, throw an error with the
message the person should see. `mime` must be the format's type:

| Format | MIME type                                                                 |
| ------ | ------------------------------------------------------------------------- |
| `pdf`  | `application/pdf`                                                         |
| `png`  | `image/png`                                                               |
| `svg`  | `image/svg+xml`                                                           |
| `typ`  | `text/plain`                                                              |
| `md`   | `text/markdown`                                                           |
| `html` | `text/html`                                                               |
| `csv`  | `text/csv`                                                                |
| `xlsx` | `application/vnd.openxmlformats-officedocument.spreadsheetml.sheet`       |
| `docx` | `application/vnd.openxmlformats-officedocument.wordprocessingml.document` |
| `json` | `application/json`                                                        |
| `zip`  | `application/zip`                                                         |

The app asks where to save and writes the file.

A `png` or `svg` export can produce one image per page. The first call
returns `{ pagesPdf: { mime: "application/pdf", dataBase64 } }`. The app counts
the PDF's pages and calls the export again once per page, with `page` set
from 1. Each of those calls returns one image as `file`. One page is saved as
is, and several as a zip of numbered files. More than 1,000 pages is refused.

## Effects

A toolbar button, a command or a menu item returns an effect, and a view's
`onEvent` returns one as `effect`. The app checks it and performs it. An effect it does not understand is
ignored.

| Effect                                                                                 | Does                                                                                   | Needs          |
| -------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------- | -------------- |
| `{ effect: "none" }`                                                                   | nothing                                                                                |                |
| `{ effect: "toast", message, kind? }`                                                  | shows a message. `kind` is `"info"` (default) or `"error"`                             |                |
| `{ effect: "insertMarkdown", markdown }`                                               | inserts Markdown at the cursor of the open Markdown note                               |                |
| `{ effect: "openMenu", items: [{ label, run }] }`                                      | shows a menu. Choosing an item performs its `run` effect                               |                |
| `{ effect: "openNote", noteId, preview? }`                                             | opens a note; `preview: true` opens it in a preview tab                                | `notes.read`   |
| `{ effect: "openTabView", viewId }`                                                    | opens one of the plugin's [tab views](plugin-views.md#tab-views), or brings it forward |                |
| `{ effect: "createNote", title, body, noteKind?, parentId? }`                          | creates a note and opens it                                                            | `notes.create` |
| `{ effect: "createNoteFromNote", sourceNoteId, parentId? }`                            | creates a note from another note, as from a template, and opens it                     | `notes.create` |
| `{ effect: "openOrCreateNote", title, parentId?, template?, data?, match?, folders? }` | opens a note, or creates it if there is none                                           | `notes.create` |

`parentId` is a folder id. Left out or `null`, the note goes in the folder
whose right-click menu the action was chosen from, else at the top of the
vault. A toolbar button clicked in the toolbar, and a command, have no
folder.

`noteKind` is `markdown` (the default) or one of the plugin's own kinds,
`plugin.<pluginId>.<kind>`. `createNote` cannot set tags; a note created from
another with `createNoteFromNote` takes its tags.

`createNoteFromNote` copies the source note's kind, content and tags, and fills
in the placeholders of the core Templates plugin, such as `{{date}}`, in its
title and text. In a Kanban board, a drawing, a handwritten note or a PDF it
fills them in only in the title. It needs the Templates plugin turned on. Like a note made by
hand, the new note also gets the tags the file tree is filtered by. A plugin's
own [`open-on-create`](plugin-manifest.md#settings) toggle can keep it from
opening.

`openNote` with an id that does not exist does nothing. `openTabView` in a
window without tabs, such as a note opened in its own window, shows an error.

A menu item's `run` can be another `openMenu`. With `notes.read` a plugin can
build such a menu itself. The Templates plugin lists the notes in a folder
and returns a menu of `createNoteFromNote`. The app leaves out an item whose
source note is of a kind whose plugin is turned off.

### `openOrCreateNote`

The app opens the note titled `title` directly in folder `parentId` and
outside the trash, or creates it there. It decides against its own up-to-date
list, one creation at a time per folder and title, so two quick calls make one
note. A plugin cannot do this itself, because its `notes` calls see the vault
as it was when the call started.

- `template: { sourceNoteId, date? }` creates the new note from that note, as
  `createNoteFromNote` does, keeping `title`. That needs the Templates plugin
  on and the source note outside the trash; otherwise the new note is an empty
  Markdown note. Date placeholders count from `date`, a local `YYYY-MM-DD`,
  instead of today.
- `data: { key: value, … }` writes the plugin's
  [data](#data-on-a-note-notedataread-notedatawrite) on a new note in the same
  step. It needs `noteData.write`.
- `match: "<key>"` finds the note by its data instead of by title and folder:
  the plugin's oldest note outside the trash whose value under that key equals
  `data[key]`, wherever it is now. The value must be a number or a string of
  at most 255 bytes. Shared folders the account does not own are not
  searched, and the note is not created in one. A note with the right title
  but without the data is not taken over.
- `folders: ["2026", "12-Dec"]`, only with `match`, files a new note in those
  folders under `parentId`, found by name or created.

```ts
return {
  effect: 'openOrCreateNote',
  title: '2026-12-08',
  parentId: (ctx.settings['folder'] as string | undefined) ?? null,
  data: { day: '2026-12-08' },
  match: 'day',
  folders: ['2026', '12']
};
```

## Host calls

Each call needs the permission listed. A call the app refuses throws
`HostError`, whose `kind` is one of these, and whose `detail` explains:

| `kind`        | Means                                                                                 |
| ------------- | ------------------------------------------------------------------------------------- |
| `denied`      | the permission is not granted. `detail` names it                                      |
| `invalid`     | an argument is malformed, unsafe or too large, or names a note the call may not reach |
| `unavailable` | the thing does not exist here: a missing program, no data folder, a note in the trash |
| `failed`      | the app tried and failed, such as an I/O error                                        |

```ts
import { HostError, storage } from '@mindstream/plugin-sdk';

try {
  storage.write('cache.json', '{}');
} catch (error) {
  if (error instanceof HostError && error.kind === 'denied')
    return { effect: 'none' };
  throw error;
}
```

Running out of time is not a `HostError`. The app stops the plugin, and the
call fails.

Calls imported straight from a WIT interface, such as `jobs` and `ink`, throw
an object whose `payload` is `{ tag, val }` instead. `tag` is one of the kinds
above or a kind of that call's own, such as `stale` for `ink`.

```ts
try {
  queue(job);
} catch (error) {
  const { tag } = (error as { payload: { tag: string } }).payload;
  if (tag === 'invalid') return null;
  throw error;
}
```

### Always available

| Call                                          | Does                                                                             |
| --------------------------------------------- | -------------------------------------------------------------------------------- |
| `log(message, level?)`, `console.*`           | writes to the app log. `level` is `debug`, `info` (default), `warn` or `error`   |
| `uuid()`                                      | a random version 4 UUID                                                          |
| `randomBytes(length)`                         | secure random bytes, at most 65,536 per call                                     |
| `hasPermission(permission)`                   | whether the person granted a permission                                          |
| `clock.now()`                                 | the local time, RFC 3339 with its UTC offset                                     |
| `clock.nowMillis()`                           | milliseconds since 1970                                                          |
| `clock.today(pattern?, offsetDays?, locale?)` | today, or `offsetDays` from today, formatted. `pattern` defaults to `YYYY-MM-DD` |
| `clock.format(time, pattern?, locale?)`       | formats a time (RFC 3339 text, `Date` or milliseconds) in local time             |
| `clock.add(time, amount, unit)`               | shifts a time in local time, returns RFC 3339                                    |
| `markdown.frontmatter(fields)`                | a `---` YAML block, keys sorted and strings escaped                              |

`pattern` takes `YYYY`, `YY`, `MMMM`, `MMM`, `MM`, `M`, `DD`, `D`, `dddd`,
`ddd`, `HH`, `H`, `hh`, `h`, `mm`, `m`, `ss`, `s`, `A` and `a`, as in moment.js,
with `[text]` for literal text. There are no week-number tokens. A `locale`
starting with `de` gives German month and weekday names; anything else gives
English. Pass `ctx.locale`.

`unit` is `year`, `month`, `week`, `day`, `hour`, `minute` or `second`. Days
and weeks are elapsed time, so a daylight saving change moves the wall-clock
time. Months and years keep the day of the month, or use the month's last day
when it is shorter.

### Notes (`notes.read`)

The metadata of notes outside the trash, never their text. Only a note kind's
renderer and a note exporter get a note's text, as `body`, for the note they
work on.

| Call                                | Returns                                                                                                                     |
| ----------------------------------- | --------------------------------------------------------------------------------------------------------------------------- |
| `notes.all()`                       | every note's `NoteMeta`                                                                                                     |
| `notes.get(id)`                     | one note's `NoteMeta`, or `undefined`                                                                                       |
| `notes.query(filter?)`              | matching notes, most recently modified first, as `[{ note, createdDay, modifiedDay }]` with `note` a `NoteMeta`             |
| `notes.countByDay({ first, last })` | `[{ day, notes }]`: how many notes were created or last modified on each local day that has any. A note counts once per day |

`NoteMeta` is `{ id, title, tags, kind, folderId, folderPath, created,
modified }`. `kind` is `markdown`, another built-in kind, or
`plugin.<pluginId>.<kind>`. `folderId` is `null` at the top of the vault.
`folderPath` is the folder names from the top down, joined with `/`.
`created` and `modified` are RFC 3339.

`notes.query` takes any of:

- `folder`: a folder id for the notes directly in it, or `null` for the notes
  at the top of the vault
- `days: { first, last }`: notes created or last modified on a local day in
  that range, as `YYYY-MM-DD`
- `titles`: notes titled exactly one of these
- `limit`: at most this many

`createdDay` and `modifiedDay` are local `YYYY-MM-DD` days, so a calendar
needs no `clock.format` per note. A vault can hold tens of thousands of notes
and a plugin's memory is capped, so prefer `query` and `countByDay` to
`notes.all()`.

### Storage (`pluginStorage.read`, `pluginStorage.write`)

A folder of the plugin's own, per vault and on this device only. Nothing else
can read it, and it does not sync.

| Call                             | Does                                                    | Needs |
| -------------------------------- | ------------------------------------------------------- | ----- |
| `storage.read(path)`             | the file as text, or `undefined` if it does not exist   | read  |
| `storage.readJson(path)`         | the file parsed as JSON, or `undefined`                 | read  |
| `storage.list(path?)`            | `[{ name, isDir, sizeBytes }]`, sorted. `''` is the top | read  |
| `storage.write(path, text)`      | writes a file, creating folders on the way              | write |
| `storage.writeJson(path, value)` | writes a value as JSON                                  | write |
| `storage.delete(path)`           | deletes a file or a folder with everything in it        | write |

Paths are relative and use `/`. `..` and absolute paths are refused. A file
holds at most 4 MiB. Deleting what does not exist succeeds.

### Programs (`nativeTools.runDeclared`)

Runs a program the manifest declares in
[`nativeTools`](plugin-manifest.md#nativetools), directly and never through a
shell. Check `available` first and keep working without the program. Both
calls need the permission.

| Call                                | Returns                                                   |
| ----------------------------------- | --------------------------------------------------------- |
| `nativeTools.available(toolId)`     | whether the program is on the `PATH`                      |
| `nativeTools.run(toolId, options?)` | `{ statusCode, stdout, stdoutBase64?, stderr, timedOut }` |

`options` is `{ args?, stdin?, timeoutMs?, outputBase64? }`. The program runs
in the plugin's storage folder, gets `stdin` and then the end of input, and
its output is read as UTF-8. `timeoutMs` defaults to 10 seconds and is kept
between 100 ms and 30 seconds, and within what is left of the call's
[program allowance](#limits). With `outputBase64: true` the output comes as
`stdoutBase64` and `stdout` is empty; use it for binary output. `statusCode`
is `null` when a signal ended the program.

### Data on a note (`noteData.read`, `noteData.write`)

A plugin can keep its own keys and JSON values on a note. They are part of the
note: they sync with it, also into shared folders, and stay when the plugin is
disabled or removed. People see which plugins keep data on a note under
**Plugin data** in its details, and can remove it there.

| Call                               | Does                                        | Needs |
| ---------------------------------- | ------------------------------------------- | ----- |
| `noteData.get(noteId, key)`        | the value, or `undefined`                   | read  |
| `noteData.keys(noteId)`            | the plugin's keys on the note, sorted       | read  |
| `noteData.find(key, first, last?)` | notes whose value under `key` is in a range | read  |
| `noteData.set(noteId, key, value)` | stores a value                              | write |
| `noteData.delete(noteId, key)`     | removes a key                               | write |

`get`, `keys`, `set` and `delete` reach only the note the call is about: the
note of a [note event](#note-events), or the note a
[job](#background-jobs-and-http) names. Any other note is refused as
`invalid`, including `activeNoteId` in a button, command or view. Those can
only use `find`, so keep what they need findable, or in
[storage](#storage-pluginstorageread-pluginstoragewrite). A plugin sees only
its own keys.

- Keys are 1 to 512 bytes. The keys and values of one plugin on one note hold
  at most 64 KiB. A `set` that passes that and makes the data larger throws
  `invalid` and changes nothing.
- Writes are stored when the export returns without an error, and dropped if
  it fails. `get` and `keys` see the call's own writes.
- A note in the trash is `unavailable`, and so is a write to a note in a
  shared folder this account can only view.
- Two devices that write different keys keep both. Two writes to the same key
  keep one of them.
- A write does not count as an edit. It sends no note event and leaves the
  note's modified time alone. If another device deletes the note before the
  write has synced, the note stays deleted.

`noteData.find(key, first, last)` works from any call. It returns the notes
outside the trash whose value under `key` lies between `first` and `last`
inclusive, as `[{ note, value }]` with `note` the note's id, ordered by value,
then id. `last` defaults to `first`.

- Only numbers and strings of at most 255 bytes are found. Other values are
  stored but never found.
- Numbers sort before strings, and strings by their bytes, so `YYYY-MM-DD`
  dates sort by date.
- Shared folders the account does not own are left out.
- It sees the vault as it was when the call started, without the call's own
  writes.

```ts
const december = noteData.find<string>('day', '2026-12-01', '2026-12-31');
```

## Note events

With `notes.watch` and a [`noteEvents`](plugin-manifest.md#noteevents) entry,
the app calls an export with `{ noteId, kind, revision }` once a note has
stopped changing for `settleMs`.

- A note is created, or its title, text or kind changes, here or by sync.
  Moving a note, changing its tags and writing plugin data send nothing, and
  neither do trashing, restoring or deleting it.
- `revision` is a number that grows with each such change on this device.
  Other devices count their own, so store it per device, or store what you
  derived from the note instead.
- Events arrive at least once, in the order notes last changed, and a note
  still settling holds back the notes after it. Make the export safe to run
  twice for the same revision.
- When the plugin is turned on, whenever its settings change, and when this
  device's handwriting recognizer changes, it gets an event for every existing
  note of its kinds, so it can catch up.
- An export that fails is logged and not retried.

## Background jobs and HTTP

Slow work, such as a request to a server, runs as a job, so no call waits on
the network. The TypeScript SDK has no wrapper for jobs yet, so import the
WIT interface directly. Its TypeScript types come with the SDK.

```ts
import { queue } from 'mindstream:plugin/jobs@0.1.0';

queue({
  dedupeKey: `page:${pageId}`,
  payload: JSON.stringify({ pageId }),
  prepare: 'prepareRequest',
  continuation: 'handleResponse',
  note: noteId, // or null
  page: pageId // or null; a page needs its note
});
```

Optional fields take `null`, not `undefined`. `queue` refuses a `dedupeKey`
outside 1 to 512 bytes, a `payload` that is not JSON or is over 16 KiB, and a
`page` without its `note`, by throwing an object whose `payload` is
`{ tag, val }`, with `tag` one of the [`HostError`](#host-calls) kinds. One
call can queue at most 1,000 jobs.

The jobs an export queues are stored when it returns without an error. A
waiting or failed job with the same `dedupeKey` is replaced. `note` and `page`
name what the job's exports may reach with `noteData` and `ink` calls.

One job of a plugin runs at a time:

1. The app calls `prepare` with `{ payload }`, the payload parsed. It returns
   `null` to finish without a request, or `{ request, context }`. `context` is
   any JSON up to 64 KiB, handed on to the continuation; it may be left out.
2. The app sends `request` and calls the continuation with
   `{ payload, context, response }`, where `response` is
   `{ status, headers, body }`, `headers` an object of header names to values
   and `body` text. Or it calls it with `{ payload, context, error }`, where
   `error` is `{ kind, message }` and `kind` is `timeout`, `size` or
   `transport`. If the continuation fails, the job fails.

Both exports can use `noteData` and `ink` on the job's note, write storage and
queue more jobs. Neither can show anything to the person: keep results where
a button or view can read them, such as on the note or in storage.

A request is `{ method, url, contentType?, accept?, headers?, body?,
timeoutMs? }`. Optional fields may be left out.

- `method` is `GET` or `POST`. A `GET` has no `body`. `body` is text of at most
  8 MiB. `timeoutMs` defaults to 60 seconds and is at most 300 seconds.
- `url` is `http` or `https` and must have the same origin as the URL in the
  setting the manifest's [`network`](plugin-manifest.md#network) names, as it
  is when the request is sent. It may not carry a user name or password. Until
  the person fills in that setting, jobs fail with "server URL not set". After
  they change it, older requests fail with "server URL changed".
- `contentType` and `accept` set those headers.
- `headers` is a list of `{ header, fromSetting, prefix? }`. The app fills
  each from one of the plugin's settings, with `prefix` in front, and leaves it
  out when the setting is empty. This is how a `secret` setting, such as an API
  key, reaches a server without the plugin seeing it:
  `{ header: "Authorization", fromSetting: "api-key", prefix: "Bearer " }`.
  `Host`, `Cookie`, `Content-Length`, `Transfer-Encoding`, `Connection`,
  `Content-Type` and `Accept` cannot be set this way.
- A sending job needs the `network.settingOrigin` permission. Redirects are
  not followed. A response over 1 MiB fails with `size`.

Network errors, timeouts, and the statuses 408, 429 and 5xx are retried after
1, 5 and 30 minutes, and the continuation sees only the last outcome. A `size`
error is not retried. A job can run more than once, so a request must be safe
to send twice.

A plugin can have 10,000 jobs and 16 MiB of payload waiting, failed jobs
included. Past that, the export that queued them fails with `queue-full` after
it returns, and a note event that could not queue its jobs is sent again once
there is room. Turning the plugin off cancels the running request and drops
its jobs.

## Handwriting (`ink.read`, `ink.writeRecognizedText`)

These calls reach only the handwritten note the call is about: the note of a
note event, or the note and page a job names. Import them from
`mindstream:plugin/ink@0.1.0`.

| Call                                             | Does                                                                                    | Needs                     |
| ------------------------------------------------ | --------------------------------------------------------------------------------------- | ------------------------- |
| `pages(note)`                                    | `{ pages, editable }`: each visible page as `{ id, signature, hasStrokes, recognized }` | `ink.read`                |
| `renderPage(note, page)`                         | `{ png, signature }`, or nothing when the page has no strokes. Only the job's page      | `ink.read`                |
| `setRecognizedText(note, page, signature, text)` | stores up to 64 KiB of text read from the page, replacing what it had                   | `ink.writeRecognizedText` |
| `isActiveRecognizer()`                           | whether this plugin is the recognizer chosen on this device                             |                           |

`png` is the image's bytes. `recognized` is `{ text, signature, plugin }` or
nothing. A plugin holding `ink.writeRecognizedText` becomes this device's
recognizer when it is turned on while none is chosen. People choose another,
or none, under **Recognizer on this device** in **Settings → Data & Backup →
Search**. A note that is not
handwritten is `unavailable`. A page's `signature` changes whenever its
strokes change. `renderPage` draws the strokes in their own colours on white,
cropped with 24 px of padding and at most 1600 px per side, and returns the
signature of what it drew. Store text under that signature. The app checks it
again after the export returns and drops text whose page changed meanwhile.
`setRecognizedText` fails with `stale`, `not-active-recognizer` or
`read-only`, besides `denied` and `invalid`.

## Limits

Each call runs in a fresh instance with:

| Limit  | Default  | Range                                           |
| ------ | -------- | ----------------------------------------------- |
| memory | 32 MiB   | 4 to 256 MiB, set with `limits.memoryBytes`     |
| time   | 1 second | 50 ms to 5 seconds, set with `limits.timeoutMs` |

The app keeps a manifest's `limits` within these ranges. Time spent waiting
for a program does not count, up to 30 extra seconds per call. Turning off,
removing or crashing a plugin cancels its running calls. At most four calls
run at once across all plugins. A fifth waits up to five seconds, then fails
with "the plugin runtime is busy".

Other limits:

- The component file: 32 MiB. The JSON an export returns: 64 MiB.
- Arguments of one host call: 9 MiB, counting the component's own string
  encoding. Going over stops the call outright, with no `HostError`, and
  keeps what earlier host calls did.
- Storage files: 4 MiB. Program input: 8 MiB. Program arguments: 64, of at
  most 4,096 bytes each.
- Log lines: 200 per call, 8 KiB each.

MiB is 1,048,576 bytes. Text sizes count UTF-8 bytes.
