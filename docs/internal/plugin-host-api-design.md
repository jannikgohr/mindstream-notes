# Plugin host API design

Which capabilities belong in the host and which in the plugin, the decided but
unbuilt note events, jobs and ink APIs, proposals for other capabilities, and
why the experimental batch interface is shaped the way it is. The batch
contract plugin authors build against is in
[Batching host calls](../plugin-batch-api.md).

## Decide by ownership and measured total cost

The host API is a capability and application contract. It need not implement
every operation a guest can compute. Boundary count is one performance input;
marshalling, bytes copied, plan construction, guest execution, host work,
startup, package size and retained memory also matter.

| Layer                        | Keep in the host                                                                                                      | Keep in the guest                                                                       |
| ---------------------------- | --------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------- |
| Authority and platform facts | Vault access, plugin storage roots, secure randomness, system clock, declared native tools, approval and cancellation | Plugin policy deciding when to request these capabilities                               |
| Application semantics        | Validated note effects, stable IDs, editor/vault consistency and permission enforcement                               | Template selection, filters, sorting, interpolation and effect selection                |
| Optional shared utilities    | Calendar/locale policy or expensive shared implementation when measured value justifies its API/size/maintenance cost | Pure parsing, transforms, algorithms and libraries that fit the guest's resource budget |

Calendar arithmetic is computable in a guest. OS timezone rules and the current
clock are host facts; a guest can instead ship its own timezone database and
receive a zone ID/time in its input. Our local-calendar experiment exposes the
resulting package/memory, update and interpreter costs. Frontmatter formatting
is also a utility, not an essential authority boundary. Its current presence
in the host is a design choice, not a universal rule for future helpers.
Keep those utilities optional and separate from privileged capabilities.

Prefer domain-sized operations where they fit: one metadata snapshot or a
bounded query is better than fetching the same note fields individually.
Return only the data the plugin needs. An opaque resource handle can be useful
for large host-owned state, but its lifetime, ownership, permissions and
cancellation contract must be explicit. A general batch does not eliminate
payload copying or replace a good bulk/query API.

## Next host capabilities

The current Wasm API has no general HTTP, note-body, attachment, credential or
event API. Declared text-checker services, artifact downloads and native
services already have separate host mechanisms; they do not grant a Wasm guest
arbitrary networking. The existing `notes` interface returns metadata, while
note writes use validated effects.

Note events, background jobs, a first form of scoped HTTP, secret settings and
ink page access are built, for handwriting recognition as their first user.
They are described under
[Note events, jobs and ink pages](#note-events-jobs-and-ink-pages). The rest of
this table is still a proposal:

| Capability                                         | Useful for                                                         | Host contract to define                                                                                                                               |
| -------------------------------------------------- | ------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------- |
| Bounded note queries and opt-in content reads      | Search, backlinks, transformations, summarizers                    | Filters, selected fields, pagination, revision IDs and separate grants for content access. Avoid returning every body by default.                     |
| Revision-checked bulk edit effects                 | Applying transformations across notes                              | Expected revisions, validation before writes, conflict results and explicit atomicity. Do not make generic host batching promise a vault transaction. |
| HTTP to manifest-declared destinations             | Service integrations, publishing and remote lookups                | The general form of the decided setting-origin requests: approved destinations, concurrency, and requests outside jobs.                               |
| Credential handles                                 | Authenticated service integrations                                 | Opaque references scoped to a plugin and destination, beyond the decided `secret` settings. No app account tokens or cookies.                         |
| Attachment handles and user-selected import/export | OCR of attachments, image processing, PDF tools and export formats | Explicit selection or vault grants, byte limits and streamed access where needed. No arbitrary filesystem paths.                                      |
| Capability and version discovery                   | Portable third-party plugins                                       | Supported interface versions and optional operations, distinct from the user's grants. A guest can choose a fallback before calling a missing import. |

### HTTP proposal

Provide a typed host request operation with method, URL, headers and byte
body. Return status, bounded headers and bytes. Treat HTTP statuses such as
404/429 as responses; distinguish permission, destination, timeout, size and
transport errors. Guests can handle JSON, application retries and service
protocols themselves. Avoid a host wrapper for each service or language.

Require an explicit networking grant plus approved scheme/host/port
destinations. A manifest update that widens destinations must require review,
even if its permission names are unchanged. HTTPS should be the default.
Loopback/LAN endpoints and plain HTTP need distinct, visible opt-in so local
LanguageTool/model servers remain possible. In the decided first form the
destination is the origin of a setting, and typing a LAN or plain-HTTP URL
into it is that opt-in. A read-and-network plugin can send granted note data
to those destinations; approval must make that clear.

The host must enforce destinations during DNS resolution and connection,
including IPv4/IPv6, redirects and DNS rebinding. Default to no automatic
redirects; any later redirect support must validate every hop and avoid
forwarding credentials across origins. Do not inherit app cookies, auth
headers, filesystem schemes or ambient proxy authority. Scope credential
handles to the approved destination and redact sensitive request details.
This needs backend enforcement rather than relying on WebView CORS.

Set explicit request/response byte caps, decompressed-body caps, concurrency
limits and connect/total timeouts. Requests must stop on cancellation, plugin
disable/remove and vault closure. Slow I/O goes through the decided job
contract, so the one-second guest budget does not expand and network waits
never hold a guest call open. Result delivery must recheck the plugin and
vault lifetime. Generic batching must not replay a non-idempotent POST; jobs
are delivered at least once, so a plugin may only queue requests that are
safe to repeat.
If network batches become useful, specify their sequential/parallel and
partial-completion semantics separately from the current synchronous batch.

This follows the scoped-access pattern in
[Figma's network manifest](https://developers.figma.com/docs/plugins/making-network-requests/)
and [Extism's explicit allowed hosts](https://extism.org/docs/install/).
[OWASP's SSRF guidance](https://cheatsheetseries.owasp.org/cheatsheets/Server_Side_Request_Forgery_Prevention_Cheat_Sheet.html)
explains why validating an initial URL alone is insufficient and recommends
disabling redirects to prevent validation bypass. These are design references,
not claims that our proposed HTTP implementation already exists or is tested.

Pure text parsing, filtering, sorting, hashing and service-specific payload
construction should stay in guests unless measurement justifies a shared
implementation. Bounded queries and host-owned jobs reduce repeated data
transfer more effectively than mirroring every small helper in the host.

## Note events, jobs and ink pages

Decided on 2026-11-20 with handwriting recognition as the first user, and
built on 2026-11-29 except for the gaps listed under
[Not built yet](#not-built-yet). Every contract here is implemented in both
hosts, the Rust backend and `src/lib/plugins/browser-host.ts`, with mirrored
tests, so neither host gets a contract the other cannot meet. iOS is out of
scope.

### Calls see a snapshot of one note

A browser plugin runs in a Worker whose imports are synchronous, so they
cannot reach the vault's SQLite worker mid-call. Both hosts therefore answer
`ink.*` from a snapshot taken before the call, and the Rust host does not use
its direct database access, so the two cannot drift:

- A call is about one ink note: a note event's note, or the note and page
  a job names in `jobs.queue`. `ink.*` refuses any other note as `invalid`,
  and `ink.render-page` renders only the job's page, so a job costs one page
  render. Handwriting recognition queues one job per page.
- `jobs.queue` and `ink.set-recognized-text` are collected during the call
  and applied after it returns without an error. Text is checked against the
  snapshot during the call, so `stale`, `not-active-recognizer` and
  `read-only` still reach the plugin, and again in the transaction that
  writes it, where a late `stale` drops the text. Jobs that do not fit fail
  the whole batch with `queue-full`: a note event then keeps its cursor, a
  job fails.

Widening either rule later extends the contract rather than replacing it.

### Handwriting recognition is a plugin

Recognition needs a model server the user picks, so it is not core. The host
owns what needs authority or consistency: reading pages, rendering them,
storing recognized text, the search index, events, jobs and HTTP. The plugin
owns policy: when to recognize, the prompt, building the request and parsing
the reply. It ships as a bundled Rust plugin, "Handwriting recognition
(OpenAI-compatible)", off by default, in the desktop, Android and browser
apps. When a job runs, its `prepare` skips pages without strokes and pages
whose text matches their current strokes, whatever the event's origin, so the
note change its own write causes costs nothing. Two devices with an active
recognizer can both read a page edited on one of them before the first
result syncs; avoiding that is best effort, and the user documentation says
to turn recognition on in one place.

The cursor and job tables and the queue rules (claiming, backoff, dedupe,
limits) are in `storage-core`, which the browser also runs in its SQLite
worker, and so is settling. Only the loops that call plugins exist once per
host.

### Note events

A plugin subscribes with a contribution, which needs `notes.watch`:

```json
"noteEvents": [
  { "on": "note.changed", "export": "noteChanged", "noteKinds": ["ink"], "settleMs": 5000 }
]
```

- One event per note, carrying `noteId`, `kind` and `revision`. No content:
  knowing that a note changed and reading what is in it are separate grants.
  There is no local or sync origin, because the recognizer treats both alike.
- The host holds a note's events until nothing in it has changed for
  `settleMs`, then delivers one event for the latest revision. Editor saves
  and sync writes settle the same way.
- Delivery uses a durable cursor per plugin export and vault, in the vault's
  local database, and is at least once. Handlers must tolerate repeats.
  Triggers give each note row a change number and time on every content
  write, so no write path, sync included, can skip them. The numbers come
  from a counter, since the highest row's number drops when a note is purged
  and would be handed out again. A migration numbers existing notes. The
  cursor only moves past notes whose event was delivered, so a note still
  settling holds it back. A handler that fails is logged and the cursor
  moves on; an export that could not run, because the plugin was turned off,
  awaits approval or vault work paused, keeps its event.
- A new cursor starts at the beginning, so enabling a plugin delivers every
  existing note of its kinds. The cursor also stores a hash of the plugin's
  effective settings and starts over when they change, however they changed,
  so notes skipped while it was unconfigured are delivered again. Becoming
  the active recognizer will start it over the same way. Starting over gives
  the cursor a new generation, and a delivery already in flight cannot move
  the new cursor.
- Trashing, restoring or deleting a note sends no event, so a change made
  just before trashing waits for the restored note's next change. Restores
  change no content, and a restored folder restores its notes without
  touching them at all.
- When a handler fails with `queue-full`, the cursor stays put and the event
  is delivered again once the queue has room. A large backlog is read in
  batches instead of being dropped.

### Background jobs

Slow work runs as host-owned jobs, so no guest call waits on the network.
A job has three exports:

1. An event or action handler queues the job with a payload of at most
   16 KiB, a dedupe key and the names of its two other exports.
2. When the job's turn comes, the host calls `prepare` with the payload. It
   returns the request and up to 64 KiB of context, or nothing to finish the
   job without a request. Building the request late keeps queued rows small
   and uses the note as it is when the job runs.
3. The host sends the request, then calls the continuation with the payload,
   the context and the response or error.

Rules:

- Jobs live in the vault's local SQLite, never sync and survive restarts. A
  request in flight when the app quits is sent again, which is one more reason
  queued requests must be safe to repeat.
- Queuing a job replaces a waiting or failed job with the same dedupe key. A
  running job finishes; its failure is not kept, and the host's own checks
  reject a result that went stale meanwhile.
- One job runs at a time per plugin.
- A job is done when its continuation returns. A guest error or trap in
  `prepare` or the continuation fails the job at once, with the error shown
  under Background work. A job left running when the app quit or the vault
  closed runs again when the vault next opens.
- The host retries network errors, 5xx, 408 and 429 after 1, 5 and 30
  minutes. The continuation is called once per attempt sequence, with the
  first response that is not retried or the error that ended the retries,
  and fails the job by returning an error. A job replayed after the app quit
  can reach its continuation again.
- Each plugin may have 10,000 jobs and 16 MiB of payload queued per vault.
  Failed jobs count toward the limit, and only the newest 100 failures are
  kept. Queuing past a limit fails with `queue-full`.
- Jobs pause while the vault is closed, while the Android app is in the
  background, and in any browser tab that does not own the vault. Running in
  Android's background scheduler is a separate integration. On Android a
  request in flight when the app is left may still finish. If the system cuts
  it, the job goes back to the queue without using a retry.
- The host draws a "Background work" section in the plugin's settings with
  queued, running and failed counts, each failure's error, Retry, Dismiss and
  Cancel all. Background failures raise no toasts, except one for the first
  failure after a plugin setting changed, so a mistyped URL is noticed. It
  opens the plugin's settings and stays until it is dismissed, one of them is
  saved again or no job is left.

Disabling a plugin is the same as removing it for everything the host runs on
its behalf: the request in flight is aborted and its jobs and cursor are
deleted. Settings, plugin storage and permission grants are kept, as they are
today. Enabling it again starts a fresh cursor.

### HTTP from a setting's origin

The first form of scoped HTTP, the general contract above restricted to jobs
and to one kind of destination. It needs `network.settingOrigin`:

```json
"network": { "destinations": [{ "setting": "endpoint" }] }
```

- The destination setting must have `scope: "D"` and no default, so only
  the user of this device chooses where requests go, by typing the URL or
  restoring their own backup. A synced or shared vault cannot redirect
  requests, and plugins cannot write settings. Until it is set, requests
  fail with "server URL not set".
- A request has a method (`GET` or `POST`), a URL, `content-type` and
  `accept` headers, headers filled from one of the plugin's own settings
  (`{ "header": "authorization", "fromSetting": "apiKey", "prefix": "Bearer " }`),
  a UTF-8 body of at most 8 MiB and a timeout of at most 300 s. The body
  crosses the guest boundary as a string, inside the guest's memory limit.
- The response has a status, bounded headers and a body of at most 1 MiB.
  HTTP error statuses are responses. Destination, timeout, size and transport
  failures are distinct errors.
- The URL's origin must equal the named setting's origin when the request is
  sent, not when it was queued. Otherwise the job fails with "server URL
  changed".
- No redirects, no cookies, no app credentials.
- The check is on the origin only. Neither host restricts the addresses a
  name resolves to: the user picks the server, and LAN servers are the
  common case. The DNS and connection rules of the general proposal apply
  to manifest-declared destinations, not to this form.
- The native host sends requests with `reqwest`, for the reasons in
  [plugin host internals](plugin-host.md#design-notes). The browser host uses
  `fetch` and so is subject to CORS, mixed-content blocking and Chrome's Local
  Network Access prompt. It checks the URL's shape as it is typed: a value
  that is not an http or https URL, or a plain-HTTP server other than this
  computer from an HTTPS page. Its failures carry
  one hint covering the causes a page cannot tell apart. What works from the
  browser, per server setup, belongs in the user documentation.

### Secret settings

A new plugin setting type, available to every plugin:

- `type: "secret"` is valid only with `scope: "D"`, so it never syncs.
  Backups leave secret values out, unlike other device settings, and a
  restore ignores any it finds.
- The settings UI masks it, with an eye in the field to show what you type,
  and Clear. A typed value saves on Enter or when focus leaves the field and
  its eye. Removing a plugin
  deletes its secret values, though it keeps its other settings, because a
  removed plugin's settings have no UI to clear them from.
- Plugin calls receive only whether it is set, never the value. The host
  inserts it through `fromSetting` in a job request or through a text
  checker's `apiKeySetting`, which must name a secret.
- A setting a plugin update turns into a secret, like LanguageTool's
  `api-key`, keeps its plain value in `plugin-settings.json` or the database
  until the app next loads that plugin's settings. Then it is sealed and the
  plain copies, including the root document's previous copy, are removed.
  Without a keystore the plain value stays where it was.
- Values never appear in job rows, errors, logs or diagnostics.
- The app keeps them in `plugin-secrets.json` at the app data root, each
  value sealed with XChaCha20-Poly1305 under one random key in the system
  keystore and bound to its plugin and setting. The file says which settings
  are set without the keystore, so masking and Clear work without it; saving
  and sending need it, and fail with a clear error where there is none. The
  last Clear removes the file and the keystore key.
- In the browser they sit in the origin's storage, where any script on that
  origin can read them. A page has no system keystore, and a WebCrypto key
  would not stop a script on the same origin.

### Ink pages and recognized text

Two permissions: `ink.read` and `ink.writeRecognizedText`.

- `ink.pages(note)` lists each page with its stroke signature, computed by the
  host, and its recognized entry, if any, and says whether this account may
  edit the note, so `prepare` can skip shared notes it could not write to.
- `ink.render-page(note, page)` returns PNG bytes drawn by one fixed recipe,
  strokes only, cropped to their bounds with 24 px padding, on white, at most
  1600 px per side, and the signature of the strokes it drew. The plugin
  stores text under that signature, not one from an earlier `ink.pages`. It
  sees the image; options wait for a second user.
- `ink.set-recognized-text(note, page, signature, text)` checks the signature
  in the transaction that writes. It fails with `stale` when the page's
  strokes no longer match, with `not-active-recognizer` for any plugin but
  the chosen one, and with `read-only` for a shared note this account may
  not edit.

Recognized text lives in the note's `ink:handwriting` map: page ID to text,
stroke signature and the plugin that wrote it. It syncs, stays outside undo
and leaves the note's `modified` alone, because nobody edited it. The editor
drops a page's entry in the edit that deletes the page or erases its last
stroke, so the text does not sync on, and the host prunes the same way on each
write it makes. Undoing that edit brings the page back without its text, and
the recognizer reads it again.

A recognizer is a plugin granted `ink.writeRecognizedText`. Each vault has
at most one active recognizer on each device; like plugin settings, the
choice does not sync. Settings → Search shows the choice, including none,
whenever a recognizer is enabled; it is the Search section under Data &
Backup. Enabling a recognizer while none is
active makes it active. Disabling the active one clears the choice, and if
exactly one other recognizer is enabled it takes over.
`ink.is-active-recognizer()` lets `prepare` skip the request when the result
could not be stored. Recognized text stays in notes when a plugin is disabled
or removed, because it is note content.

The stroke decoder, renderer and signature are Rust in a crate both hosts
build, with tiny-skia and a PNG encoder, so both send the same image for the
same page. The TypeScript codec writes strokes, so a parity test keeps the
Rust decoder in step with it. The rendered image does not need to match the
editor canvas.

Search reuses the ink index in `notes.pdf_text`. Its staleness signature,
`ink_background_signature` in Rust and `backgroundSignature` in TypeScript,
also covers recognized pages, and a test in each language asserts the same
string. Rust cannot rebuild that text alone, because PDF background text comes
from pdf.js. A write clears the note's cached text through the existing
signature check, and the host emits `index-stale`, which wakes the
TypeScript sweep in either host, since the sweep otherwise runs only at
startup and after sync. Outdated text stays indexed until it is read again;
it still finds the note, and the sheet below marks it.

An open ink editor is not told about host writes. That is safe: ink saves
merge into the stored state rather than replace it, and the editor does not
show recognized text.

Ways to see and undo the state:

- The ink note menu gets "Recognized text", a read-only sheet with each page's
  text and whether it is current, outdated or not read yet.
- Settings → Data & Backup → Search gets "Remove recognized text", which says
  how many notes
  it touches, deletes `ink:handwriting` from every ink note in the vault this
  account can edit as a synced edit, and clears this device's active
  recognizer so the text does not return until the user picks one again. It
  reports shared notes it could not edit. Another device with an active
  recognizer reads the pages again, including results it finishes offline,
  and the confirmation says so.

### Not built yet

- Showing a retrying job's last error. A request that cannot connect retries
  after 1, 5 and 30 minutes before the job fails, so until then an
  unreachable server shows only as a waiting job, without the toast.

A host write is a synced edit like any other: it moves the note's `rev`, so
the next sync pushes it. Turning recognition on in a vault with existing ink
notes therefore touches each of them once.

## Plugin data on notes

Built in both hosts. A plugin's data on a note lives in
`notes.plugin_data_state`, a small Yjs document of its own (NULL for none),
shaped like `tags_state`: one root Y.Map per plugin, named by the plugin id,
each value the JSON text. The code is `storage-core/src/plugin_data.rs`, the `note-data` WIT interface and
`noteData.read` / `noteData.write`.

- Root maps rather than one shared map of maps: two devices that first write
  for a plugin at the same time would each make the inner map, and the merge
  would keep one. Concurrent writes to different keys both survive, deletes
  propagate, and two writes to one key resolve the same way everywhere.
- A column of its own rather than a map in the editor's document, so every
  note holds data whether or not an editor has made its document,
  `CreateNote::plugin_data` writes data with the note, and plugins can search
  by it.
- Each value is stored as its JSON text in one string entry, so neither host
  converts JSON numbers to Yjs ones and back.
- Calls follow [one note's snapshot](#calls-see-a-snapshot-of-one-note): the
  note of a note event or the note a job names, refused as `invalid`
  otherwise. Commands and other actions get no note yet; giving them the
  active note later widens the contract.
- The cap is 64 KiB of key and value bytes per plugin per note, for local
  writes only: a write goes through when the result fits or is no larger
  than before, so data a merge took past the cap can still shrink. Sync never
  refuses. A write is checked against the snapshot during the call and again
  in the transaction that stores it. The writes a call made to a note are
  stored together, the last one per key winning; if they no longer fit when
  stored, none are.
- A write is a synced edit (`notes_rev` counts the column) but no edit of the
  note: `modified` and `change_seq` stay, so no plugin, the writer included,
  gets `note.changed` for it, and an open editor never conflicts with it.
- It syncs as the note payload's optional `plugin_data_state`, which an app
  without the field carries back as an unknown key. A pull and a push retry
  merge it as they merge tags, and a pull that leaves this device holding
  entries the server lacks keeps the note unsent. A read-only share takes the
  server's. Moves and backups keep it. Conflict copies and unsynced copies
  start without it, and restoring a version leaves it as it is.
- The data stays when the plugin is disabled or removed. The note details
  list the plugins with data on the note, installed or not, and remove one
  plugin's data as a synced edit, by deleting every key in its map. A
  read-only share hides Remove and the backend refuses it.
- `note_plugin_data` indexes values for search: JSON strings of up to 255
  bytes as TEXT and numbers as INTEGER or REAL, so ISO dates and numbers
  order as values. Objects, arrays, booleans, null and longer strings are not
  indexed. Triggers on `notes` mark a note whose data changed in
  `note_plugin_data_stale`; `plugin_data::settle` derives the marked notes
  again. Everything that reads the index settles first, so a write path that
  does not settle (a pull, a restore) makes the index late, never wrong.
- `note-data.find` answers from the plugin's index rows, read into the call
  snapshot like `notes.query` (`plugin_data::index`, `note_index` in the
  Rust host, `noteIndex` in the browser host), so neither host reaches the
  database during a call. Both hosts filter it with the same order SQLite
  uses for the index. Notes in folders other accounts shared with this one
  are left out: their markers are that account's, and a Journal must not
  open someone else's daily note as its own.

Not built: a vault-wide "remove this plugin's data from every note", and
data for notes a command or action is about.

## Why fewer crossings can take longer

Host imports are in-process Wasmtime calls, not WebView IPC or network
requests, so a batch only pays off when the crossings it saves cost more than
building the plan, lowering it across the ABI, validating it and copying the
results back. On a physical Android device, date-heavy template rendering was
slower batched than scalar: p95 0.564 against 0.533 ms ahead-of-time compiled,
and 2.34 against 1.54 ms under the Pulley interpreter, where the extra guest
code is interpreted while the host's date helpers stay native. Both paths still
did all 61 date operations; batching does not deduplicate work. A mixed
workload gained 4–7%. Those timings predate the current failure record, so
repeat the app startup, memory and package size measurements before the batch
interface ships.
