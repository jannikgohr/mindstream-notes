# Browser support

The browser app stores local notes in OPFS SQLite through a dedicated Wasm
worker. Hard reloads and closing the owning tab retain committed notes,
folders, attachments, history, and editor CRDT state. The app installs, opens
offline and updates itself. Served by a sync server, it signs in, syncs,
shares and edits live with that server. A public
[web demo](https://jannikgohr.github.io/mindstream-notes/) runs without an account.

The earlier `/sqlite-proof/` page remains a separate compatibility check. It
uses a different database and lock from the app.

## Run the browser app

Install Rust's Wasm target, Clang with a WebAssembly backend, LLVM's archiver,
and the binding generator pinned by `src-tauri/browser-wasm/Cargo.toml`.
On Ubuntu, `sudo apt-get install clang lld` supplies the C tools.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.126 --locked
pnpm install --frozen-lockfile
pnpm dev
```

Open `http://localhost:1420/`, create and edit a note, then hard reload.
`pnpm dev` builds the worker Wasm before starting Vite. `pnpm build:browser`
builds both Wasm and the static frontend. Tauri uses
`pnpm dev:native` and keeps its existing native toolchain requirements.

## GitHub Pages demo

`pnpm dev:demo` opens an isolated demo vault at
`http://localhost:1421/mindstream-notes/`. `pnpm build:demo` builds the static
site and Wasm module. The demo has editable samples, a banner with links to the
app and to self-hosting, and a reset action that asks before deleting the demo's
notes and attachments. On a phone the banner is one line, its actions behind a
toggle. The samples (`src-tauri/browser-wasm/src/demo/<language>/`) come in the
app's language when the vault is created or reset, English otherwise; the page
sends its language with the request that opens the vault.
The demo's Reset also forgets the vault's settings, layout and plugin switches
(`DEMO_STATE_KEYS` in `src/lib/browser/vault.ts`), and deleting the vault's
OPFS directory takes plugin storage with it. Theme and language stay. A QA
reset keeps settings and layout.

The demo has no service worker and its pages link no manifest, so a browser
neither caches it for offline use nor offers to install it. A visitor comes for a few minutes, and
the service worker's precache would triple a first visit (about 10 MB gzipped
instead of 3 MB) and leave 26 MB behind. An installed demo that Reset or the
browser can wipe would be a trap. Kit builds no service worker in `demo` mode
(`svelte.config.js`), and `src/hooks.server.ts` drops the manifest link from the
prerendered pages. No release has deployed a service worker to Pages. If a
later demo ships one and then drops it again, it needs a `service-worker.js`
that unregisters itself, because the old one answers pages from its cache
first.

The demo uses the reserved isolated vault identifier `pages-demo`. Its notes and
recovery data are separate from the normal browser vault and the default QA vault.
Its build leaves out `/vault-picker/` and `/sqlite-proof/`, which only the app
and `pnpm test:sqlite` use.
Use `pnpm test:demo` after building to test the production files under the Pages
subpath. To preview manually, run
`BROWSER_BASE_PATH=/mindstream-notes pnpm preview`.

`.github/workflows/pages.yml` deploys when a release is published. It checks
out that release tag, builds and tests the demo, then publishes the tested
artifact to GitHub Pages. Pull requests that change the demo's own files, and a
weekly run on `main`, build and test it without deploying. The build compiles
Typst to Wasm, so the workflow leaves other pull requests alone. Set the repository's Pages source
to GitHub Actions once. The workflow runs on the release tag, so the
`github-pages` environment must allow tags matching `v*` as well as `main`
(Settings → Environments → github-pages → Deployment branches and tags), or the
deploy job is rejected. The default build path is `/mindstream-notes`; override
`BROWSER_BASE_PATH` for another repository name or an empty path on a custom
domain, and set it the same way for `pnpm test:demo`.

## Hosted by the server

The sync server serves `pnpm build:browser` at its own origin. Its Docker image
builds the app in a stage of its own from the same checkout and copies
`.output/build` to the directory `MINDSTREAM_WEB_DIR` names, so an image always
carries the app of its own commit. The files are not embedded in the binary,
which keeps `cargo build` and the server's CI free of the Wasm and Node
toolchains. The `server-only` target leaves the app out; the end-to-end test
stack builds that one.

`backend/server/src/web.rs` serves the files. Paths under the server's own
namespaces (`/api`, `/admin`, `/join`, `/healthz`) never fall through to the
app, because axum hands an unmatched path under a nested router to the outer
fallback. Only `/_app/immutable/` is cached as immutable; everything else is
`no-cache`, which the service worker relies on: its own script and the storage
Wasm keep fixed names. The server reads
every HTML file at startup and allows its inline scripts by hash in a
Content-Security-Policy modelled on the Tauri one. Excalidraw also lists
`esm.sh` as a font source; the policy blocks it, as Tauri's does, and the local
copies under `/excalidraw/` load. To check the hosted app by hand, run the
server with `MINDSTREAM_WEB_DIR=.output/build` and open it on `localhost`.

A web build also carries that policy in its pages, as a `<meta>` tag, because
GitHub Pages and most static hosts send no header. Kit writes the tag from
`scripts/browser/page-policy.mjs`; `pnpm build` leaves it out, since the Tauri
app sets its own. Where the server hosts the app both apply, so a source has to
be in both lists. The tag does less than the header: browsers ignore
`frame-ancestors` in it, and a worker loaded from a file runs under the headers
of that file alone. Someone who hosts a copy should send the header as well if
they can.

## Offline loading and updates

A production browser build registers `src/service-worker.ts` from
`src/lib/browser/app-update.ts`, scoped to the base path, so it works at the
server's root and under a subpath alike. It registers once the tab's first
vault open has ended, or at once in a tab that shows the vault picker: a first
install downloads the whole app, and started with the page it would share the
network with the storage engine the start waits for. The app, `pnpm dev` and
the Pages demo never register it. To try it, run
`pnpm build:browser && pnpm preview`: after the first visit the service worker
answers, Ctrl+Shift+R skips it for one load, and DevTools → Application →
Service workers removes it.

### What it caches

On install it caches everything a start or a later feature loads, about
28 MB: Kit's list of built files, the static files with the storage Wasm, the
prerendered pages, and the Web Worker bundles. Kit's list leaves the workers
out, the storage worker and the plugin components among them, so
`scripts/browser/precache-files.mjs` writes their names to
`_app/immutable/precache.<build>.json`. KaTeX's WOFF and TTF copies stay out,
since every browser that runs the app takes WOFF2. Excalidraw's 14 MB of
fonts, mostly CJK subsets, are cached when first used, and so is the Typst
compiler (see [Plugins](#plugins)), in a cache of its own that keeps only the
newest compiler. If one file fails, the
install fails and the browser tries again at its next check, so a version is
cached whole or not at all. Non-hashed files are revalidated rather than
taken from the HTTP cache, because GitHub Pages lets browsers keep them for ten
minutes. The storage engine is asked for under the URL the page's worker used
(`?v=<build>`), so the copy that worker just downloaded only revalidates.

A deploy can land while an install runs, and the files that keep their names
would then come from the next build. The same list holds digests of the files
in `static/`, the storage Wasm included, and the install checks them and that
each page names only chunks of its own build. A mismatch fails the install,
and the next check installs the newer version.

It answers only the app's prerendered pages and the files it knows. The API,
`/join`, any other path and WebSockets go to the network untouched. Pages come
from the cache first, so a start never waits on the network and always loads
one consistent version.

### When a new version takes over

A tab checks for a new service worker when it loads, every hour, and when it
comes back after ten minutes away. The new worker installs in the background
and takes control at once. A tab then loads the new version on its next load,
or reloads itself when two things hold:

- it has been hidden for ten seconds, or nobody has used it for 30 minutes;
- nothing is pending: no draft in the recovery journal (an editor's content
  before its save), no storage request in flight (a sync or another request
  to the server included), no frame of a live room on its way out, no import,
  no open dialog, no focus in a text field outside the editors, and no sign-in
  kept for this tab only, which a reload would end.

When the journal is unavailable, unsaved edits are invisible to that check,
so the tab waits for its next load. The journal would replay edits after any
reload, but a reload under someone's hands still loses their place, an open
menu or text in a dialog. The browser's default, waiting until every tab has
closed, would leave a tab that stays open for weeks on an old version. The
ten seconds cover editors that buffer before the journal sees an edit: the
drawing bridge writes scene edits at most every 180 ms, and a hidden tab runs
timers late. An image upload that lands is written at once.

### Two versions at once

The vault lock keeps two storage workers off one vault whatever their versions.
A tab still on the old version keeps loading its own code: the previous
version's cache stays until a second newer version activates, and the service
worker answers old hashed files from it. The storage worker asks for
`storage.js` and `storage_bg.wasm` with `?v=<build>`, and the service worker
answers from that build's cache, so an old tab whose worker restarts after a
deploy never pairs its code with the new engine. A tab two versions behind
falls back to the network, as every tab did before.

The build id is Kit's `version.name`. `svelte.config.js` picks it once per
build and hands it on as `VITE_APP_BUILD`, which the storage worker reads.

### Installing

`static/manifest.webmanifest` uses relative URLs, so one file serves every
base path. Chromium reports no installability errors in the tests. Firefox for
Android installs from the same manifest, and desktop Firefox's support depends
on its release; neither is tested. Safari uses the manifest and
`apple-touch-icon` for Add to Home Screen and Add to Dock, also untested.
The icons come from `src-tauri/icons`, see its README.

### Keeping the data

A browser may clear a site's data, the vault included, when the device runs
low on space, unless the site's storage is persistent. After the first write
in each page load, an import or a restored or merged backup included, the app
calls
`navigator.storage.persist()`. Chrome and
Edge decide without asking, from engagement and whether the app is installed
or bookmarked. Firefox asks the user, and Safari decides itself. The demo does
not ask, because its notes are samples it can reset. Settings → Data →
Browser storage shows whether the data is kept and how much space it uses,
and asks again.

### Tests

`pnpm test:pwa` builds the app twice with different build ids and serves the
builds itself, the way the server does, so a test can deploy the second build
or stop the server. It checks the manifest and installability, a start with
the server stopped, and a tab on the first build that keeps loading its old
files after the deploy, then reloads only once hidden and its last edit saved.
It checks that the first install starts after the storage engine has
downloaded and revalidates the engine instead of downloading it again. A third
build under a subpath checks the worker's scope and an offline start there. It runs in Chromium and Firefox; Linux WebKit has no OPFS, so the app
can't open a vault there. `pnpm test:demo` checks that the demo has neither a
service worker nor a manifest. The other suites block the service worker, which would only cache.

## Sign-in, sync and sharing

The browser signs in to the server that hosts the page, and to no other: the
server is the page's origin, so the server needs no CORS, and there is no
address to type. `src/lib/browser/server.ts` asks the origin for
`/api/v1/mindstream/info/` once. Where nothing answers as a Mindstream server
(`pnpm dev` without a backend) the account pages say so and sync stays off.
The Pages demo never asks, since no server can host it: it decides from its
build flag, leaves out the Shared view and setup's account step, and its
Account & Sync page points to the app and to self-hosting. To develop against a backend, start one and run
`MINDSTREAM_DEV_SERVER=http://127.0.0.1:<port> pnpm dev`; Vite then proxies
`/api`, sockets included, to it.

**One engine.** The app's sync, sharing and account rules live in
`src-tauri/sync-core`, which the storage worker links like the app does. The
client library and the engine are written `async` and `maybe_async` makes them
blocking everywhere but wasm32, so the app, its tests and the server's tests
run the code they always ran. In the browser every request goes through
`fetch`. The trap: an `.await` left out compiles natively and is a future that
never runs on wasm, which is why CI lints the wasm32 build of `sync-core`.

**Beside the queue.** The worker runs storage requests one at a time. A request
for the server (`remote` in `protocol.ts`, `browser-wasm/src/remote.rs` in Rust)
starts at once instead and settles later, so notes open and save while a sync
waits on the network. The vault's connection sits in the shared `Db` lock, and
a sync takes it for one closure at a time, never across a request, as the
app's does. A sync and a share change that moves a folder between spaces take
turns behind an async lock, as the app's scheduler lock makes them. Closing
the vault and restoring a backup wait for remote requests to end.

**The saved session.** The app keeps the key to its saved Etebase session in
the system's keyring. A browser has none. Rust makes the same random secret and
saves the account under it; the worker seals the secret with an AES-GCM key
created with `extractable: false` and stores both in IndexedDB
(`mindstream-sessions`, keyed by vault), see `credentials.ts`. The page never
sees the secret. **Remember on this device** is checked by default. Unchecked,
nothing is stored and the session lives in the worker, so it ends with the tab
and a reload. Sign-out, a session the server ended, and clearing site data
remove it. Sign-in, sign-out and restoring run their server command and
their saved-session change as one step, one after another
(`saved-sessions.ts`), so a sign-out started while a sign-in is still saving
removes what that sign-in saved. A sync that finds its session ended forgets
the saved one only if no sign-in or sign-out came after the sync started. If
IndexedDB refuses the removal, a notification says the sign-out is incomplete,
since a reload may sign in again. The room keys a sync keeps are sealed under a key derived from the
secret, as in the app.

**Around a sync.** `src/lib/browser/account.ts` takes the place of the app's
Rust scheduler and events: it runs the schedule while the tab is open, emits
`sync-running` (true, then false), `sync-completed`, `sync-unreachable`,
`sync-incompatible`, `sync-failed` and `session-ended` on the page's event bus
(`tree-pulled` comes from `vault.ts`), and flushes the editors' pending saves
first, so **Sync now** sends what is on screen. No change feed reaches a
browser (the feed takes the session token in a header), so the invitations are
listed again after each sync, and what other devices change arrives at the next
tick, or when the user comes back to the tab. A return makes one sync, a third
of the interval after the last good one at the earliest and 10 s after one that
failed. So switching tabs asks the server at most three times as often as the
schedule, and on **Live** a return waits 10 s at most. The tab's own changes go
out within seconds on **Live**, by the same rule as the app's: the engine tells
the page when a command left something to send. Live editing works as in the
app: the room ticket comes from the worker and the editor opens the socket.

**Conformance.** `pnpm test:browser-sync` builds the server, a native client
made from `sync-core` (`sync-core/examples/native_client.rs`) and the browser
app, starts the server serving that build, and checks that what one engine
writes the other reads: notes and folders both ways, a folder shared each way
with an edit going back, a remembered and a tab-only sign-in, and two browsers
editing one note through its room. It writes to the Postgres
`MINDSTREAM_TEST_DATABASE_URL` names.

What the browser leaves out for now: account security (second factor, backup
codes, recovery key, password, devices), the quarantine of items that do not
read, and repair tools.

Chromium does not let a page set `User-Agent`, so the browser also names itself
in a `Mindstream-Device` header, which the server prefers for the account's
device list. A server before 0.5.2 lists a Chromium browser by its raw
`User-Agent`, and so does a session that began before the update.

## Testing modes

| Command             | Storage                                           | Default URL              |
| ------------------- | ------------------------------------------------- | ------------------------ |
| `pnpm dev`          | Normal persistent browser vault                   | `http://localhost:1420/` |
| `pnpm dev:fixtures` | Seeded in-memory UI fixtures, discarded on reload | `http://localhost:1421/` |
| `pnpm dev:qa`       | Persistent SQLite test vault named `qa`           | `http://localhost:1422/` |

`dev:fixtures` skips the Wasm build. `dev:qa` builds Wasm and uses the same
worker and shared Rust operations as the normal app. Override the port with
`--port 1423`. To keep another set of QA data, set
`VITE_BROWSER_TEST_VAULT=review pnpm dev:qa`. Names use 1 to 48 lowercase
letters, digits, or hyphens and start with a letter or digit. Invalid names
fail instead of falling back to the normal vault.

The QA badge shows the active test vault. **Reset test data** closes the
current worker and reloads. The fresh worker obtains that test vault's lock,
removes its OPFS directory, and creates a seeded database. Its pending drafts
and retained recovery copies are cleared before the app reads any notes.
Normal vaults, other test vaults, and their recovery data remain intact, even
when they share an origin. Close other tabs using this test vault before
resetting. Reset runs once during startup, before any notes load. A refused or
interrupted reset blocks notes with an error, including after a reload. It
never retries through later storage calls. Close the other owner, then click
**Reset test data** explicitly to retry.

Reset clears note data and recovery copies for this test vault. It keeps
settings, onboarding progress, and the saved tab layout. Test vaults share
those with the origin's first vault; tabs for deleted notes are dropped.
The normal development and build commands force normal storage even if the
shell or `.env.local` contains testing flags. Use the dedicated fixture or QA
commands to select those modes.

`pnpm build:fixtures` and `pnpm build:qa` produce the corresponding static
builds. Serve them with `pnpm preview --port 1421` or `--port 1422`.
These modes are baked into the build; preview does not switch storage modes.
Use `pnpm build:browser` for a normal persistent browser build.

`pnpm test:e2e` builds the fixture mode for UI tests. `pnpm test:sqlite` checks
the normal persistent backend in fresh browser contexts, retaining each
context during reload and second-tab checks. `pnpm test:qa` verifies the
isolated vault and reset action against real SQLite, including normal and
other test vaults on the same origin. Its Wasm build runs before Playwright
starts the server timeout. WebKit uses a temporary profile and
skips storage cases when OPFS is unavailable.

## Vaults

A browser keeps several vaults per origin, managed from the same vault menu
the app uses. `src/lib/browser/vaults.ts` holds the list in localStorage
(`mindstream:browser-vaults:v1`) and decides which vault a tab opens;
`vault-manage.ts` creates, renames, deletes and opens them.

- **The first vault stays put.** It has the ID `default`, keeps
  `.mindstream-browser-vault`, its lock and its recovery keys, and its settings,
  layout, preferences and plugin switches keep their keys from before there
  could be several. An origin with no list behaves as a list holding only it,
  so the list is first written when a second vault is created. Other vaults get
  a UUID and their own directory (`.mindstream-browser-vault-<id>`), lock and
  recovery keys, and start empty, as new vaults do in the released app.
- **A tab picks its vault once.** `?vault=<id>` names it, and the page writes
  the parameter into its URL, so a reload or bookmark keeps it. Without one it
  opens the vault a tab last opened or focused. A tab never opens an unlisted
  vault, which would create it again.
  Switching saves editors, layout and settings, then loads the page on the
  other vault; the native app's new window is a new tab. Two tabs can own two vaults at once, and the menu marks a vault
  another tab owns as open there. A page cannot bring another tab forward, so
  opening such a vault is refused with a message. An installed app
  (`display-mode: standalone`) has no tabs: it offers no second window, and
  its vault texts say "window" where a tab says "tab" (`tTabOrWindow`).
- **The picker stands in when a tab can't open its vault**, as native shows
  its picker window when the vault used last fails to open. The root layout
  checks before it loads the app: a `?vault=` that is not listed, or a vault
  another tab owns, shows the picker in place of the app. The check runs once
  per page load (`browserPickerReason`), and the storage connection refuses to
  open a vault in a picker tab, because modules the page loads, such as the
  session refresh in `auth.svelte`, reach for it first. A worker stopped by a reload lets go of its vault a
  moment late, so the check waits up to 1.5 seconds for the lock before it
  counts the vault as owned. Tiles show each vault's colour and mark those
  another tab owns; opening one of those is refused with the switcher's
  message. The tiles follow other tabs every 3 seconds. Choosing or creating
  a vault loads the page on it, with the invite link the tab was opened with,
  as native keeps one while its picker is up. Two tabs that start at once can both pass the check, so the second
  still reports the vault busy and reloads once it is free. The picker
  always opens in its own tab, so the "Vault opening" setting stays hidden.
- **Per-vault state follows the app.** Vault settings, the tab layout, sort
  order, open sidebars and plugin switches belong to the vault. Device
  settings, sidebar widths, theme presets and onboarding are shared by the
  origin. Tabs take in device settings, widths and vault list changes another
  tab saves. A tab saves only the settings it changed since its last save,
  over what is stored now, and keeps those when another tab's save arrives,
  so the last tab to change a setting wins it. A tab whose worker reconnects
  reads settings again and puts its unsaved changes back on top. Language and
  light/dark mode follow another tab's change. Until the first vault saves
  its own settings bucket it reads them from the device key, so another
  vault's first save copies them out first. A setting with no definition left,
  such as a disabled plugin's, stays in the vault bucket it was saved to.
  With more than one vault the tab title starts with the vault's name.
- **Deleting** asks first, refuses the tab's own vault and the last one, and
  takes the list's Web Lock and then the vault's lock without waiting, so a
  vault another tab owns cannot be deleted. It removes the directory, then
  the list entry, then the recovery journal and every localStorage key
  ending in `:vault:<id>` (`forgetVaultState`). Name anything else kept per
  vault, such as its sign-in, that way or forget it there. Setup left running
  in the deleted vault is released, so another vault can start it. Opening a vault
  checks the list under
  the same lock, so a vault deleted meanwhile is not recreated.
- **The list is brought in line with storage** (`reconcileVaults`) under the
  list's lock each time a tab loads, and before a change to a list that does
  not read cleanly. Entries without a usable id are dropped, and one without
  a name is named after its id. A vault directory with no entry is listed
  again under its id: notes nobody can reach are worse than a vault the user
  deletes a second time. The keys and recovery journal of an id with neither
  an entry nor a directory are forgotten. An entry without a directory stays,
  since a vault gets its directory when it first opens. So a tab closed
  partway through a deletion leaves either a listed vault to delete again or
  keys the next load forgets. An origin without a list keeps none, and test
  vault directories are left alone.
- QA test vaults and the Pages demo keep their one isolated vault, show
  only its name and never show the picker.

## Persistence and ownership

The app permits one owning tab per vault, browser profile, and origin. A second tab
shows the vault picker (see [Vaults](#vaults)), where the owned vault is marked
open in another tab and becomes available once that tab closes. Browser editors synchronously copy pending content
into a localStorage recovery journal before their save debounce. The next owner
replays that content into SQLite before reading the vault. An editor over a Yjs
document copies the whole document with the first edit after a save. The edits
after it add only their Yjs updates, each before the browser shows it, so typing
in a large note does not copy it for every key. The updates hold no Markdown or
board text; recovery renders the body from the document they make. Up to 0.5.0, Markdown
notes had a Source view whose typing the journal kept under its own key; the
next owner turns such a copy into a history version of its note, or keeps it as
a retained copy when that fails. Recovery never relies on unload handlers: Firefox stops the page's
script when its reload command starts, so a `pagehide` save can die halfway.
Successful saves remove only their own recovery copy, preserving edits made while a save waits.
Editor saves carry a token that SQLite commits in the same transaction as the
note. Recovery can identify an earlier committed save even if its response was
lost or the backend normalized the content. A later independent content write
invalidates that token, including writes that restore identical content.
Recovery never recreates purged notes or changes note metadata. Copies that
conflict with newer saved content, fail validation, or cannot be written are
retained separately, with a notice and a download action. They do not block
opening other notes. The journal stores CRDT bytes as base64 to reduce quota use.
It uses the same browser profile and origin as OPFS; clearing site data removes both stores.
If recovery storage is unavailable or full, SQLite saves still run, but pending
edits need a save acknowledgement before closing the tab.

At `/sqlite-proof/`, save a marker and reload to exercise the separate proof
database. Its close button releases ownership without closing the tab.

```sh
cargo test --locked --manifest-path src-tauri/Cargo.toml -p mindstream-storage-core
pnpm exec vitest run src/lib/browser/client.test.ts
pnpm exec playwright install chromium firefox webkit
pnpm test:sqlite
```

The generated files live in `static/browser-wasm/` and are ignored by Git.
`pnpm build:wasm` uses the workspace lockfile. `pnpm build` copies those files
into the static app output when they exist. A regular native build does not
need the Wasm toolchain.

## Storage choices

`src-tauri/browser-wasm/Cargo.toml` pins `rusqlite`, `sqlite-wasm-rs`,
`sqlite-wasm-vfs` and `wasm-bindgen` exactly. Rusqlite links a specific SQLite
Wasm ABI and the VFS a matching `rsqlite-vfs` ABI, so change them together,
rebuild and repeat the browser checks. The `wasm-bindgen-cli` you install must
match the pinned `wasm-bindgen`.

A dedicated worker owns one connection and one OPFS sync-access-handle pool.
It uses rollback journals and `synchronous=FULL`. Native connections keep
using WAL. An exclusive Web Lock covers the whole pool because installing
the pool acquires its file handles. A second tab that got past the
picker's check receives `databaseBusy` before it installs the VFS, queues for
the lock and reloads once the owner closes. Closing or terminating the worker releases ownership. Requests run in sequence, and the
client rejects pending requests if the worker fails or times out.

This follows the upstream [VFS constraints](https://docs.rs/crate/sqlite-wasm-rs/0.5.1)
and [OPFS access-handle pool design](https://sqlite.org/wasm/doc/trunk/persistence.md#vfs-opfs-sahpool).
The pool needs a secure context and a dedicated worker. It does not require
COOP/COEP headers. There is no in-memory fallback after an OPFS failure.
A browser without a secure context, OPFS or Web Locks, or whose OPFS refuses
to open (some private windows), gets the worker's `unsupported` error, and the
app shows one page saying so with the download link instead of a window where
nothing works.

The app uses `.mindstream-browser-vault/notes.sqlite3` in the origin's private
filesystem, and `.mindstream-browser-vault-<id>/notes.sqlite3` for each further
vault. The proof uses `.mindstream-sqlite-proof/proof.sqlite3`. Neither can
open a native vault. Fresh app databases receive the shared seed once, as
ordinary notes. Emptying an existing vault does not seed it again.

A database from before the schema baseline has no `application_id` and is never
opened as a vault. The worker renames it to `obsolete-<time>-notes.sqlite3` in
the same pool and starts a fresh one. Nothing reads the old file again. It
stays because deleting a vault is not the worker's call, and it goes when the
site data is cleared. A database written by a newer build is refused
and left in place.
Browser storage belongs to the origin, so changing hostname, scheme, or port
selects different storage. Clearing site data deletes it. For eviction see
[Keeping the data](#keeping-the-data). Private browsing behavior still needs
product-level handling.

## What the checks cover

The native and Wasm builds call the same migration runner and behaviour check,
and the browser tests run the compiled Rust against real OPFS with no mocked
SQLite: fresh migration, FTS5, rollback and a CRDT round trip. Playwright covers reload and close persistence
through the real editor (including edits still inside the save debounce),
second-tab refusal, ownership transfer and owner-tab termination, and
`vaults.spec.ts` covers an origin from before vaults, two tabs owning two vaults,
and switching, renaming and deleting across reloads.

The production tests pass in Chromium and Firefox. The WebKit project uses a
separate persistent profile per test because its temporary contexts disable
OPFS. The Playwright 1.61.1 Linux WebKit build also exposes no OPFS API in a
persistent profile, including over HTTPS. The suite explicitly skips WebKit
storage tests only when it reports `unsupported` and its OPFS API is absent.
WebKit storage remains unverified. See the
[Playwright storage documentation](https://playwright.dev/docs/api/class-browsercontext#browser-context-storage-state).
Safari on real devices, mobile browsers, storage exhaustion, and
interrupted-write recovery need further validation before browser support
ships.

The pinned VFS is patched locally in `src-tauri/vendor/sqlite-wasm-vfs`. One
patch adds `rename_db`, which sets an old database aside without copying it
through memory.
Its upstream reserved-lock callback always reports a competing connection,
which prevents hot-journal rollback after an interrupted write. The patch uses
the app's one-connection-per-file rule to permit recovery and flushes pool
filename metadata. A deterministic browser test forces cache spill, terminates
the worker inside an uncommitted transaction, and checks that all 300 original
rows are restored. See the [upstream report](https://sqlite.org/forum/info/ccf76ca4225ab38f)
and the vendored `PATCHES.md` before updating this dependency.

## Shared code

`src-tauri/storage-core` has no Tauri dependency. It owns the canonical
migrations, note and folder mutations, attachment bookkeeping, history, local
share permissions and scope changes, trash operations, signatures, PDF text,
word counts, setup notes, search, ink state writes, backups, the notes importer,
and note and tag CRDT operations. Native
modules forward to it and preserve their existing command signatures and
structured error codes. Migration SQL and CRDT encodings stay the same.

`src-tauri/browser-wasm` installs the browser VFS and exposes shared operations.
Rust deserializes each request into `VaultRequest` before it can execute.
`src/lib/browser` holds the typed command map, dedicated worker, and asynchronous
client. `invokeOrFallback` routes supported browser operations to this client
and applies the existing response validators. Browser file-byte helpers and
setup note inserts use the same store. Saves resolve after the shared mutation
commits. Storage failures propagate to the UI, with no fallback to memory.

A request and its answer are JSON, but a file travels beside it: an upload or a
PDF import posts the `Blob`, which costs the page no copy, and a fetch transfers
the bytes back. `src-tauri/browser-wasm/src/files.rs` moves them in chunks,
because Wasm memory never shrinks again. The commands still accept and return
`bytes` in the JSON, for tests and for a tab whose worker is older than the Wasm
file it loads.

The in-memory store remains available to unit tests and to the existing UI
fixture suite with `VITE_BROWSER_MOCKS=1`. That flag is for disposable test
builds. Normal browser development and browser builds use persistent storage.
Browser application events use an in-process event bus; native commands and
event delivery keep using Tauri.

## Emptying old trash

A tab applies **Trash retention** itself, on start and every hour while it is
open. Signed in, it goes by the account's value as every device does, see
[server-design.md](server-design.md#trash-retention). The rest of this section
is about a vault that never had an account. A signed-out one that did purges
nothing.

Up to 0.5.1 the web app showed the setting and never purged, so a vault can hold
trash its user expects to keep. The first sweep that would delete something
shows a notice instead (`src/lib/trash/notice.svelte.ts`), and sweeps wait until
the user answers **OK**. Opening the setting from the notice does not
count as an answer, and neither does choosing a longer time there. The sweep
after OK is the next hourly one or the next start, never the moment of the
click.

Only **OK** is an answer, kept per vault under
`notes-app:trash-notice:v1:vault:<id>`. A sweep that finds nothing to purge
decides nothing, because old trash can still come in. Signing in and restoring
or merging a backup forget the answer for the same reason. The desktop and
Android apps always purged and have no such notice without an account.

## Getting data out

**Export vault** writes one zip with the same layout the app writes to a
folder. Where the browser has `showSaveFilePicker` (Chromium), the zip streams
to the picked file. Firefox and Safari have no picker, so `createExportZip`
builds the whole zip in memory and downloads it, and a large export needs that
much memory. It holds Markdown, drawings, PDFs, and attachments, and leaves out the
trash. The zip format used here stops at 4 GB and 65,535 files. Notes past that
limit count as export errors in the result, and the archive stays valid.

**Back up now** downloads a backup the app can open. Both platforms prepare the
snapshot through `storage-core/src/backup.rs`, so device secrets and plugin
state stay behind on either. The browser also drops its save receipts. It
writes manifest format 1, because format 2 requires the portable resources the
app adds, and a reader uses that rule to spot incomplete backups. So a browser
backup holds no plugin data: plugin files live in OPFS under `plugin-data/`
(see [Plugins](#plugins)), and plugin and vault settings in localStorage, both
outside the database. Carrying them would take format 2's resources, written
from the Worker.

The storage worker only copies the vault's file into a buffer, in one read
between two requests, so the copy is one moment of the vault and nothing waits
for the rest. `backup.worker.ts` does that rest: it opens the copy in memory,
takes out what stays on the device, runs `VACUUM INTO`, hashes and packs. It
ends afterwards, because Wasm memory never shrinks. The copy still holds device
secrets and leftovers of deleted notes, so it must not go anywhere that can
reach the disk, a Blob included. With more than a fifth of the file free, the
storage worker runs `VACUUM INTO` first, which takes longer but keeps the free
space out of memory. Making a backup takes a few times the vault's size in
memory, so backups are made one after another, and a vault above 1 GiB is
refused with a clear error. _Replace_ needs that backup first, so such a vault
can only be merged into. **Export vault** still works for those. While _Replace_
makes its backup, a dialog keeps the user from editing: an edit made then would
be in neither the backup nor the new vault.

`src-tauri/src/backup/fixtures/browser-backup.zip` is a real browser backup, and
a native test imports it. Regenerate it with
`BROWSER_BACKUP_FIXTURE=<path> pnpm test:sqlite` when the format changes.

**Restore from backup** opens backups from the browser or the app, which share
their checks through `storage-core`. A browser restores the database only. The
plugins, plugin data, and preferences in a native backup stay behind, and the
import dialog says so. The same 1 GiB limit applies.

_Replace_ never starts without a copy the user can reach. The app keeps a
pre-restore file in its data folder, but a file in OPFS would be out of reach, so
a browser downloads a backup first, and asks the user to confirm it finished
and was saved on their device. Cancelling that confirmation or a failed backup
stops the restore before anything changes. SQLite's backup API then copies the staged database over the
vault in one transaction and the page reloads. A tab that dies during the copy
rolls back through the rollback journal. A sqlite test stops the worker after
the copy's first page write to the vault file, terminates it, and checks that
the vault reopens with its old notes.

_Merge_ uses the same `merge_into` as the app and needs no reload.

**Import notes** runs the same importer as the app, for folders of Markdown,
Obsidian vaults, Joplin exports, and Evernote `.enex` files. The picked files stay
in the browser's file handles, and Rust reads one range at a time through a
`FileReaderSync` on the worker, so a large export is never held in memory whole.
A browser has nowhere to unpack a `.jex`, so `TarFiles` reads it in place. A
folder pick does not report empty folders, so those are not created.

The whole import is one transaction. Batches still flush every 500 notes or
64 MiB of attachments, so SQLite spills uncommitted pages to the database file
under its rollback journal instead of holding them in memory. A worker busy in
Rust cannot read a cancel message, so **Stop** terminates it; reopening rolls
the journal back, so nothing is imported. A terminated worker releases the
vault lock a moment later, so reopening after one waits briefly for that, or
the next call would report another tab.

`e2e-tests/sqlite/fixtures/native-backup.zip` is a real native backup. When the
format or the schema changes, write a new one with
`NATIVE_BACKUP_FIXTURE=<path> cargo test -p mindstream-notes --lib produce_native_backup -- --ignored`
from `src-tauri`, and keep it readable by the browser tests.

## Plugins

The browser registers the bundled plugins whose manifest says
`"runtime": "wasm"`, which today means Graph, Journal, Templates and Typst, and runs the same
`plugin.wasm` the app runs. `scripts/browser/plugin-components.mjs` is a Vite
plugin that transpiles each component with jco when it is imported as
`plugin.wasm?component`. Vitest uses it too, so the unit tests run the shipped
components. It inlines the core modules as base64 and strips jco's
`new URL(..., import.meta.url)` fallback, which Vite would otherwise turn into
an asset glob over the plugin folder. Each component is its own lazy chunk.
Only the plugin Worker may import them: Vite emits a second copy for a page
bundle that does. The page reads the manifests from `bundled-manifests.ts`.

`src/lib/plugins/browser-host.ts` implements the host interfaces. Its clock,
frontmatter writer, permission checks and refusal messages follow
`src-tauri/plugin-runtime`, and `browser-host.test.ts` mirrors the Rust tests.
Keep the two in step. The clock parses RFC 3339 by hand, because `Date` accepts
`24:00` and rolls 30 February over to March where chrono refuses both.

The browser runs no programs, but it stands in for one native tool: Typst's
compiler, built to Wasm from `src-tauri/typst-wasm` (`browser-tools.ts`). The
Typst plugin calls `native-tools.run("typst", ...)` as in the app, and only
the `typst compile` arguments it sends are understood. Its editor shows the
PDF preview and its PDF, PNG and SVG exports are offered. The compiler has
the fonts Typst ships and nothing else: no system fonts, no other files and
no `@preview` packages, which fail with a diagnostic. `tinymist` stays
native-only, so there is no live preview with click-to-source.

The compiler is about 37 MB (16 MB gzipped), far too much to precache for a
plugin that is off by default. `pnpm build:typst` puts the wasm-bindgen
output in `.output/typst-wasm`, and `scripts/browser/typst-compiler.mjs` emits
it under `typst/<content hash>/`, outside Kit's file list. The plugin Worker
loads it before the first call that may need it, which keeps the download out
of the call's deadline, and keeps it for later calls. The service worker
caches it on first use, so Typst renders offline after that. The Pages demo
has no service worker, so there only the HTTP cache keeps it. If it fails to
load, offline before first use for instance, the tool is unavailable for that
call, the plugin answers source only, and the next call tries again. A build
without the files, which includes `pnpm build`, leaves Typst source only, and
so does `MINDSTREAM_TYPST_COMPILER=off`, which the browser e2e and browser sync
suites set so they neither build nor use it. `build:browser`,
`build:demo` and `build:qa` build it; dev servers use whatever a build left.

As in the app, time spent in the tool is credited back to the call's deadline
within a ceiling 30 s past it (`NATIVE_ALLOWANCE`): the Worker reports when a
run starts and ends. The tool's own `timeoutMs` is clamped as
`native_timeout_ms` clamps it, so the limit never reaches past the ceiling. The compile
runs synchronously inside the guest's host call, and without cross-origin
isolation nothing there can wait for another Worker, so the compiler stops
itself: it takes the run's deadline, its allocator looks at the clock every
1024 allocations and traps once the deadline has passed, and the run reports
`timedOut` as a killed process does in the app. A phase that allocates little,
rasterizing a PNG for instance, can run past the deadline; a compile that
returns late still reports `timedOut`, and one that reaches the ceiling has
its Worker ended. A trap, from the deadline or a Rust
panic, leaves the instance unusable and its memory held by the Worker's module
map, so the next run loads a fresh instance and the page ends that Worker once
it has no calls left.

`batch` (`browser-batch.ts`) runs each command through the same scalar import
a plugin would call, so permissions, paths and per-operation limits are the
scalar ones. Plan validation, result accounting and failure records follow
`wasm/batch.rs`, and `browser-batch.test.ts` mirrors its tests. There is no
deadline check between commands: an overrun terminates the Worker instead.

Calls run in one module Worker per plugin (`plugin-runner.ts`), with a fresh
instance each time. `limits.timeoutMs` is clamped like the app's
`limits::WASM` policy, 1 s by default and 5 s at most, and an overrun
terminates the Worker. A Worker runs one call at a time. The guest's time runs
from when the Worker starts it, component loaded, to when it returns, both
timestamps taken in the Worker, so neither a slow first download, the call
ahead of it, the write-back of storage nor a busy page counts. A guest that
returns past its deadline fails with the budget error, as it would in the app.
The page still decides on its own clock when to end a guest that has not
returned, so a page blocked past the deadline can end a call whose `ended` was
already on its way. Calls queued in an ended Worker are cancelled with it. Wasm memory is defined
inside the component, so the page cannot cap it as Wasmtime does. That is
acceptable only for components the app ships. A third-party plugin would also
need install before it could run here.

Everything a call sends crosses `postMessage`, so the note snapshot and grant
list must be plain arrays. A Svelte state proxy fails the structured clone.

Plugin storage (`browser-storage.ts`) keeps a plugin's files where the app
does, in `plugin-data/<plugin id>` inside the vault's OPFS directory, so
deleting a vault or resetting a test vault removes them with it. That is why
it uses OPFS and not IndexedDB, and OPFS is a real file tree, so directories,
listing and recursive deletes need no model of their own. Host imports are
synchronous and OPFS is not. Before a call of a plugin granted
`pluginStorage.read` or `.write`, the Worker reads the plugin's directory into
memory, the call works on that copy, and its writes and deletes go back in
order after it returns, failed or not, before the reply. One tab owns a vault,
so nothing else writes there meanwhile. Paths, the 4 MiB file limit, listing
order and refusals follow `host.rs`; a directory lists with size 0, and OPFS
has no symlinks to refuse. The Worker also posts each write and delete to the
page as it happens, and when the page ends an overrunning call, a fresh Worker
writes back what the page received before it runs the next call, so the call
keeps its writes as in the app. A call that returns writes back itself, but
only after the page has acknowledged `ended`, so the page never ends a Worker
halfway through a file. Changes still in flight when the page ends the Worker
are lost: the last moments before the deadline, or more on a busy page.
Closing that gap would take a synchronous OPFS journal opened before the
guest starts, and a replay that waits out the lock a terminated Worker holds. Every call reads every file, which suits state files but not a large
store. Backups leave plugin data out (see **Back up now** above).
`vite.config.ts` builds Workers as ES modules with the component plugin,
because the plugin Worker imports components lazily.

The on/off switch is saved in localStorage per vault, under
`notes-app:browser-plugins-enabled:v1` for the first vault and with
`:vault:<id>` appended for the others. Typst starts off, as its manifest asks.

## Spelling

The browser checks spelling itself. The Rust dictionaries need the backend, so
in a web build `usesBrowserSpellcheck()` (`lib/diagnostics/editor-diagnostics.svelte.ts`)
turns prose fields to `spellcheck="true"` and `checkSegments` returns nothing,
so the app never draws its own squiggles beside the browser's. Native builds
keep the webview's checker off. The prose fields are the WYSIWYG and source
editors, note titles, Kanban card descriptions and PDF comments.

Inside those fields, text that is not prose carries `spellcheck="false"`. In
the WYSIWYG editor that is inline code and note and user links, matching what
the app's checker skips, and also hashtags and plain @names. The source editors
skip hashtags and @names in Markdown and plain text only, because `#` and `@`
are code in Typst. Code blocks are CodeMirror, which turns spellcheck
off on its own. In the source editor and card descriptions, the ranges the
diagnostics syntax ignores are marked in the same update as the edit, because
the browser checks a word as soon as it is typed. A plugin grammar with
patterns runs in a Worker, so its ranges follow a moment later.
Fields for names, tags, searches, URLs, credentials and settings stay off.

`language.spellcheck.enabled` still applies in the browser. Languages, the
dictionaries and the personal dictionary are `nativeOnly`: the browser uses
its own languages and dictionary. Plugin text checkers do not run in the
browser. The LanguageTool browser extension attaches to the same fields
instead. A production build cancels unhandled right-clicks, but lets them
through in browser text fields, because the browser's menu holds the
suggestions.

## Native-only features

The browser hides what only the native app can do: the tray, start on login,
global shortcuts, the custom title bar, the signed updater, the data folder,
vault window choices, and Android live ink. In-app keyboard shortcuts still
work. Note popouts are hidden too, because a second tab cannot own the vault.
Vault windows become tabs (see [Vaults](#vaults)), and the vault opening
setting stays hidden: a tab switches in place, or in a new tab on request.

Mark a setting, section, or category with `"nativeOnly": true` in
`src/lib/settings/schema.json` to hide it in a browser, or a setting or
section with `"browserOnly": true` to hide it in the app. A browser-only line
in **Security** points to the installed app for what the browser leaves out. Keep `platforms` for
OS filtering. It matches a browser by the OS it runs on, so a Linux browser
counts as `desktop`. `editor.desktopToolbar` is an example of a desktop setting
that belongs in the browser.

## Remaining increments

Third-party plugins stay app-only, and LanguageTool checks stay out of the
browser.

1. Add storage recovery and desktop/mobile release validation. Local
   persistence does not establish a releasable browser app.
