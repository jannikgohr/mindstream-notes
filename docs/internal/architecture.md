# Architecture

How Mindstream Notes fits together, end to end. For setup and builds see
[BUILDING.md](../BUILDING.md); for the by-design trade-offs the sync/history model
carries see [limitations.md](limitations.md); for the trust boundaries and the
security risks we accepted see [security-review.md](security-review.md).

## The big ideas

- **Local-first.** The local SQLite database is the source of truth. The app is
  fully usable with no account; sync is additive, not required.
- **CRDT note bodies.** Every note body is a Yjs/yrs document, so concurrent
  edits (across devices, or live between peers) merge instead of clobbering.
- **Optional end-to-end-encrypted sync.** When signed in, the server only ever
  stores ciphertext, both at rest and in live rooms. It knows who is in a room
  and who may write, but not what they write.
- **One storage core, two hosts.** The same Rust storage code runs natively
  inside Tauri and, compiled to Wasm, in a browser worker on SQLite over OPFS.

## Repository layout

```text
src/                    Svelte app: UI components, stores, editors, API bridge
  lib/onboarding/demo-notes/  Welcome Markdown bundled with setup
src-tauri/              Tauri app: commands, keyring, sync schedule, vault runtime
  storage-core/         Notes, assets, history, search, import, migrations
  sync-core/            The sync engine and sharing, without Tauri
  host/                 Who owns a vault, its settings, session and sync
                        schedule, without Tauri
  cli/                  The `mindstream` program, on top of host
  browser-wasm/         Storage core compiled for the browser worker
  plugin-runtime/       The Wasm plugin host
backend/server/         The sync server (AGPL-3.0), see server-design.md
backend/scripts/        Driver for the disposable server the e2e suites use
plugins/                Plugins bundled with the app, with their built .wasm
plugin-sdk/             Plugin SDKs, the WIT contract, shipped plugin sources
packages/svelte-kanban/ Fork of the board renderer
protocol/               The room protocol and invite-link format, specified once
vendor/etebase-rs/      The Etebase client library, changed here
e2e-tests/              Browser, backend and real-app end-to-end suites
docs/                   This documentation
```

## Layers

```mermaid
flowchart TB
    subgraph FE["Frontend — Svelte 5 / SvelteKit (src/)"]
        UI["UI · editors (markdown / ink / freeform / PDF) · stores"]
        CP["Live-collab providers (E2EE WebSocket)"]
    end

    Bridge["API bridge — src/lib/api · invokeOrFallback()"]
    Wasm["Browser vault (storage-core in a worker)"]
    Mock["Mock store (tests only)"]

    subgraph BE["Rust backend — src-tauri"]
        Rust["Tauri commands · storage-core · sync · keyring"]
    end

    DB[("mindstream.db (per vault)")]

    subgraph SRV["mindstream-server (self-hosted, one URL)"]
        API["Accounts · encrypted storage · sharing"]
        Rooms["Live rooms · change feed"]
        PG[("Postgres")]
        API --> PG
        Rooms --> PG
    end

    UI --> Bridge
    Bridge -->|inside Tauri| Rust
    Bridge -->|browser| Wasm
    Bridge -.->|"VITE_BROWSER_MOCKS=1"| Mock
    Rust --> DB
    Rust -->|"sync (at rest, E2EE)"| API
    CP -->|"live updates (E2EE)"| Rooms
```

## Desktop vault runtime

An ordinary desktop launch elects one coordinator for its environment root.
The coordinator owns the vault index, desktop integrations and root recovery.
Each open vault has its own worker process, holding an OS lock on the vault,
its own SQLite connection and settings, and its own browser store. Main and
note popout windows share that worker. Mobile and isolated e2e devices run a
single vault directly; pass `--supervised-vaults` to test several vaults in one
root.

Switching vaults in one window saves and closes the source worker before the
target is shown, through a durable `vault-handoff.json` record that startup can
resume. A record that is corrupt or names another root, vault or build is set
aside as `<name>.unresumable-<uuid>`, so recovery never blocks startup. A main
window hidden to the tray for 15 minutes with no popout open is destroyed while
its worker keeps syncing (see [memory.md](memory.md)). Once its last worker
exits the coordinator exits too, unless close-to-tray is on or a sticky note is
open.

Sticky notes are windows of the coordinator, not of a worker, because people
paste secrets into them. An ordinary note would put the text into version
history, backups and sync. A sticky note's text stays in its page and is gone
when the window closes, which is why quitting asks first and an update refuses
to restart while one has text. Only converting it to a note sends the text on,
to the worker of the vault the tray captures into.

Locks, root documents, startup and deletion are in
[storage ownership and recovery](storage-ownership-and-recovery.md).

## Frontend (`src/`)

Svelte 5 + SvelteKit render the UI. Editors are surface-specific: markdown uses
Milkdown/ProseMirror with `y-prosemirror`; ink is a Svelte canvas driven by
Pointer Events, with an Android-only Kotlin `CanvasFrontBufferedRenderer`
overlay for live-stroke latency; freeform embeds an Excalidraw island; PDFs
render through pdf.js.

- **API bridge — [`src/lib/api/`](../../src/lib/api).** One thin module per
  command surface (`notes.ts`, `collections.ts`, `sharing.ts`, …). Each call goes
  through `invokeOrFallback` in [`api/core.ts`](../../src/lib/api/core.ts).
  Inside Tauri it `invoke()`s the Rust command. In a browser it sends the
  command to the browser vault ([`src/lib/browser/`](../../src/lib/browser)),
  which runs the same storage core compiled to Wasm. Unit tests and the
  `VITE_BROWSER_MOCKS=1` fixture suite (`pnpm dev:fixtures`) use the in-memory
  [`api/mock-store.ts`](../../src/lib/api/mock-store.ts) instead.
- **Stores — [`src/lib/stores/`](../../src/lib/stores).** Svelte-runes state
  (`.svelte.ts`): the note tree, the active note source/status, the note-history
  bridge, profiles, signatures.
- **Live-collab providers — [`src/lib/sync/`](../../src/lib/sync).**
  [`collab-provider.ts`](../../src/lib/sync/collab-provider.ts) (markdown/PDF) and
  `ink-web-collab-provider.ts` talk to a note's room through
  [`room-socket.ts`](../../src/lib/sync/room-socket.ts). Every Yjs update is
  AES-GCM-encrypted under a key derived from the note's own key, which the
  server never has; the frame layout is in that file's header.

## The IPC boundary

The frontend never imports Rust directly — it `invoke()`s `#[tauri::command]`
functions. Errors flow back through `AppError`
([`src-tauri/src/error.rs`](../../src-tauri/src/error.rs)), which maps Rust errors
to IPC error strings. Note data lives in SQLite. Root/vault configuration and
recovery records use locked filesystem documents; the frontend holds view state
and pending edits.

## Rust backend

Storage lives in [`src-tauri/storage-core/`](../../src-tauri/storage-core/src),
shared by the native app and the browser build: notes, folders, assets,
history, search, import, backup merge, the yrs document and the SQLite
migrations. The modules in `src-tauri/src/` with the same names are thin Tauri
adapters around it. Natively, one SQLite `Connection` sits behind a `Mutex` on
the app state ([`db.rs`](../../src-tauri/host/src/db.rs)), held only for a
single query.

The schema starts from one baseline at `user_version` 1, marked with a fixed
`application_id`. Later changes append to the migration list. Opening a vault
moves a `mindstream.db` without that id to `mindstream-obsolete-<time>-<uuid>.db`
next to it and starts a fresh database, since nothing can upgrade a file from
before the baseline. Nothing reads the old file: 0.5.0 and 0.5.1 imported a
0.4 vault from it, and 0.5.2 removed that import. A database with a higher
`user_version` than the app knows
is refused with a message to update the app, and stays where it is.

The search index (`note_search`) can be one note behind. Indexing a 200 KB
note takes about ten times as long as saving it, so the triggers only mark a
changed note in `note_search_stale`. It is indexed once nothing has written to
the vault for 12 seconds or more (`search::settle_when_quiet`, called by a loop
in the app and a timer in the browser's storage worker). A search that comes
sooner indexes it first (`search::settle`), and so do the triggers when another
note changes. When a search can't, as on a full disk, it answers from the index
as it is. Code that reads `note_search` itself has to settle first.

The triggers call an SQL function, `nfc`, which `migrations::run` registers on
the connection. A connection that writes a note's title, text or tags, or
searches, such as a script that opens the file directly, must register `nfc`
first or it fails.

A migration that touches every note can take a while: number 7 rewrites index
entries at about 2 ms each, 45 s for 20,000 notes. The browser stops its worker
when opening a vault takes over 10 minutes, which rolls the migration back
(`OPEN_TIMEOUT_MS` in `src/lib/browser/client.ts`).

Every time column holds integer milliseconds since the Unix epoch, and so does
every time in a sync payload. Commands hand times to the frontend as RFC 3339
strings, converted in the row mappers (`storage-core/src/time.rs`).

- **Assets.** An asset is keyed by its space and an id that never changes,
  and a note finds it in its own space. It is kept while a note of its space
  references it (the `asset_refs` table, not the note that created it) and is
  stored by content hash, so identical bytes within one space are stored once.
  A move copies it into the new space under the same id; see
  [limitations](limitations.md).
- **Note history.** Point-in-time DEFLATE-compressed snapshots of a note's
  markdown in `note_versions`. Deliberately **local and never synced**: each
  device keeps its own timeline. A _restore_ is applied by the editor as a
  normal CRDT edit, so the restored content converges across devices through
  the ordinary sync path (replaying an old CRDT state blob would be a no-op).
- **Vaults — [`profiles.rs`](../../src-tauri/host/src/profiles.rs).** Each vault is a
  self-contained directory `…/profiles/<id>/` with its own `mindstream.db`,
  account session, settings and backups. A `profiles.json` index at the app-data
  root records the last-used vault; live ownership comes from OS locks, not
  this index. `MINDSTREAM_PROFILE_DIR` (dev/e2e only) selects a vault directory;
  `MINDSTREAM_ROOT_DIR` separately isolates root documents and credentials for
  real-app test devices. An open vault keeps a `summary.json` (live note
  count, sync server and username) for other windows' vault menus, which never
  open another vault's database; a browser vault keeps it in localStorage.
- **Auth — [`session.rs`](../../src-tauri/host/src/session.rs).** The password is
  never stored: a random 32-byte key encrypts the saved account state; the
  **key** goes in the OS keystore (Credential Manager / Keychain / Secret
  Service) and the **encrypted blob** + username + server URL go in
  `etebase.session`. Both halves are required to unlock, so leaking the file
  alone yields nothing. A machine without a keystore can keep the key in a file
  that `mindstream login --key-file` names. `etebase.session` records the path,
  so the app finds the key too; the app itself never chooses a file.
- **Without windows — [`vault.rs`](../../src-tauri/host/src/vault.rs).** The
  `mindstream` program opens a vault itself, under the same lock. It leaves two
  kinds of vault to the app and says so: one whose settings are still in the
  web view, and one with a backup waiting to be restored. What a command does
  to an open vault is a request in `admin.rs`.
- **Local API — [`api/`](../../src-tauri/host/src/api).** The process that owns a
  vault serves it on a free loopback port and writes that port, with a secret,
  to the vault's `api-endpoint.json`. The secret admits `/admin`, which is how
  the `mindstream` program controls a vault another process has open. Tokens
  admit `/v1`, whose routes are all in `api/notes.rs`. Programs know only the
  port in the settings: whichever serving process gets it runs the gateway
  there, which finds a token's vault and passes the request on. When that
  process ends, another one takes the port. A new route belongs in the table in
  `answer()` and has to go through `Reach`, which knows the folders of a token.
  The tools for AI agents (`api/mcp.rs`) are a client of this API like any
  other. The gateway offers them at `/mcp`, and `mindstream mcp` on standard
  input and output.
- **Search.** Free-text matcher in `storage-core/src/search.rs`: AND token
  semantics, score `+10` per title hit / `+1` per body hit, with snippet +
  highlight ranges. [`api/search-matcher.ts`](../../src/lib/api/search-matcher.ts)
  mirrors it for the mock store (kept aligned by tests).
- **Backup — [`backup/`](../../src-tauri/src/backup).** A zip of `manifest.json`,
  a `data.db` snapshot and, from format 2, the portable settings and plugin
  files. Import supports preview, staged-restart restore and in-process merge.
  See [backup portability](backup-restore-portability.md).
- **Import — [`import`](../../src-tauri/storage-core/src/import.rs).** Markdown
  folders, Obsidian, Joplin and Evernote, in Rust because the target is a
  million-note vault. See [import-performance.md](import-performance.md).
- **Also here:** PDF text extraction (`pdf_text.rs`), vault export
  (`notes_export.rs`), the macOS native menu (`native_menu.rs`), tray, hotkeys,
  and desktop settings. Exporting a single note to PDF or other formats happens
  in the frontend ([`src/lib/note-exporters/`](../../src/lib/note-exporters)).

## The CRDT document model

A note body is a `yrs::Doc`, wrapped by
[`yrs_doc.rs`](../../src-tauri/storage-core/src/yrs_doc.rs) so nothing else
imports `yrs`. The wire format is the **v1** update encoding to match what the
JS editor produces. This encoded state is the source of truth that travels in
sync.

A note's kind names the shape of its state. A Markdown note's is the editor's
`prosemirror` XML fragment, saved through `y-prosemirror`, and only the editor
writes it: a save with a body and no state is refused once a note has one
(`storage-core/src/notes.rs`). Plugin documents keep a single `body` Y.Text.
A body-only save to one diffs the Y.Text against the new body with `similar`
and replays the edits on it, and a pull writes the body from the merged text.
A plugin document with a body never goes up without that text (one of a
version this app does not write goes up as it is). One made with a body and
one saved for the first time are seeded by `yrs_doc::seed`, whose client is
named after the note and its body, so every device seeds the same body alike.
One the push finds without a state goes up with that seed and keeps what it
has.

## Sync

The engine and sharing live in `src-tauri/sync-core`, which knows nothing of
Tauri. A caller hands it the database, the restored account and a
`session::Session`, and owns what surrounds a sync: the stored session, the
schedule, the change feed and the events. The app's `src/sync` and
`src/sharing` hold those parts and the commands. The caller also checks the
server's protocol level before a sync (`RunError::from_server_check`).

Natively a sync blocks, and the app runs it on a blocking thread. In the
browser every call that reaches the server is async over `fetch`.
`maybe_async` turns the one source into both, here and in the client
library, so a function that reaches the server is written `async` and its
`.await`s disappear outside wasm32. Two traps follow. A call left without
`.await` still compiles natively, and on wasm it is a future that never
runs, so CI lints the wasm32 build too. A closure cannot await, so code that
reaches the server stays out of closures: pages are walked with
`sharing::Pages`, and a push that starts over runs its next pass in a loop.

- **Vault sync — [`sync/mod.rs`](../../src-tauri/sync-core/src/sync/mod.rs).** One Etebase
  collection, `mindstream.vault`, backs the local store. What an item is sits in
  its metadata: a folder (placement metadata), a note (a msgpack `NotePayload`
  carrying the yrs CRDT state and the tags' CRDT state plus
  parent/position/trash), an attachment, a signature or a favourite, which
  names a note the account marked and lives in the vault whatever space the
  note is in. Each sync finds or creates the collection (the server keeps one
  per account), pulls by its one `stoken` and applies what came kind by kind
  ([`sync/pull.rs`](../../src-tauri/sync-core/src/sync/pull.rs)), so a note's folder is in
  place before the note. It writes up to 20 items in one commit, and fewer
  when another caller waits for the database (`Db::wanted`). When an item or
  the commit fails, nothing of the group stays and its items are applied one
  by one. The trap: a write in the group that passes over its own error can
  have lost the transaction, and what follows it would be stored alone. The
  sync then pushes the rows that changed (below) via
  `ItemManager::transaction`, folders first, in parts of at most 1,000 items
  and about 8 MiB (`push::parts`): released servers refuse a request with
  more than 10,000. Each part is acknowledged before the next goes up, so an
  upload that is cut off loses one part, and attachments are read from the
  database a part at a time. The pull's apply is the only merge. Where a
  revision the push fetched is not the one this device last merged (the
  `etag` of its `live` item), another device put it up after this sync's
  pull: the push applies it as the pull would (`push::pull_unseen`)
  and that kind's push starts over from its rows. A transaction that fails
  with `Conflict` met one put up after the fetch. The server stores nothing
  then, and names the items it refused (`wrong_etag`): the push holds those
  back, sends the rest again at once, and the next pass takes in the held
  ones and starts over with them alone. Queued deletes split the same way.
  Folders do not: a batch can swap two folders' places, so a part goes up
  whole or not at all, as do a move's two halves. A request the server or a proxy
  refuses as too large (413, or a plan's `item_too_large`) is halved, first
  half first, until the parts go up; a single item refused waits with the
  space's notice, and the rest of the push goes on. Once a request was
  refused for size, every later batch of the same sync goes in parts no
  heavier than the heaviest that went up (`push::Room`, never stored).
  Folders go up parents first, as they stand on the device, so the server
  holds a tree after each part. A folder batch cut this way holds back the
  part that meets a conflict, a move's included, and every part after it, and
  a folder too large on its own stops its space's push as before. A folder
  that waits keeps back the folders and notes in it: another device would
  leave them at the top of the space, and the folder's own item, once it
  comes, does not bring them back in. Among notes, a move that meets a change
  holds back every later move of its batch. A later move or trash so
  stands, and the push never builds a revision from anything but the local
  rows. A delete, or a move into a folder this device does not have yet,
  keeps its row back for the next pull. Each kind gets four passes; past
  them what is left waits for the next sync, and so do the later kinds of
  that space's push (a note never goes up before its folder). Queued
  deletes left over hold nothing back. A device that keeps rewriting a note
  so delays that note and the later kinds of its space; the rest of the
  batch goes up. One that keeps rewriting a folder delays its space's push.
  Neither delays another space.
- **Sync bookkeeping — `sync_items` and `rev`.** What this device knows of the
  server's items is one `sync_items` row per item of a space: `live` for the
  local row it is, `retiring` for a delete still to send. A row needs pushing
  while `rev > pushed_rev`. Triggers move `rev` on every change to what an item
  carries, and a push sets `pushed_rev` to the `rev` it read, so an edit made
  during a push stays ahead of it. The trap: a write that records sync
  (applying a pulled item, acknowledging a push, a repair other devices make
  too) sets `rev` or `pushed_rev` itself (`sync_items::SYNCED`, `unchanged`),
  or the trigger counts it as an edit and the pull is pushed back. One pull
  does mark a sent note for a push: when its CRDT holds what the pulled
  revision lacks, another device's push wrote over the edit, and the edit
  goes up again. A sign-out
  keeps `sync_items`, and another account signing in drops it
  (`sync::changes::sign_in`). `moves_seen` stays apart: it holds deletes other
  devices made, not items this device has. The `held` column of `sync_items`
  is unused: nothing sets it since deleted folders stay deleted (#341), and
  dropping it means rebuilding the table, whose `CHECK` names it.
- **Live collaboration.** The collab providers exchange encrypted Yjs updates
  through the note's room on the server (above), separate from at-rest sync.

## Sharing a folder

A shared folder ([`sharing/`](../../src-tauri/sync-core/src/sharing),
[`sync/scopes.rs`](../../src-tauri/sync-core/src/sync/scopes.rs)) is one collection of
type `mindstream.shared`. Its folders, notes and attachments are items in it,
told apart by type exactly as in the vault, and its content is a small manifest
naming the root folder. The server says who owns it. So sharing is one
invitation and one membership, with no state in which someone holds part of a
folder.

Locally each space is a row of `spaces`: the vault, and one per shared folder
with the collection's uid as its id. It holds the space's pull cursor and what
this account is in a shared folder (role, owner, shared by me), all from what
the server lists for the collection. Every synced row names its space in
`space_id`, which cannot be NULL, and nothing cascades
from a space: leaving a folder, stopping a share or losing one says what
becomes of its rows before the space goes. The top folder of a shared folder
has `anchor` set. The `account` table records which account the database
syncs with and the account's cursor.

Sharing **re-homes** the subtree: every row under the root is moved into the
collection's space and detached from the vault, and `sync::scopes` pushes and
pulls it there. Items created in or moved into a shared folder later inherit
the space. A row is in one space, so it lives in exactly one collection. Scoped sync is best effort: an
error there is logged, never propagated, so a broken share can't wedge the
user's own vault sync.

## The backend stack

The optional server ([`backend/`](../../backend/README.md)) is one program on
Postgres behind **one URL**. It keeps accounts and encrypted storage, speaking
the protocol of the Etebase client library the app ships, and it hosts the
live rooms that notes of every kind are co-edited in. The client is configured
with just that URL.

A room is a note's item on the server. The Rust side asks for a ticket with
the session it holds and hands it to the editor, which opens the room socket
with it, so the session token never reaches the WebView. The server knows who
is in a room and drops document changes from members who may only read. Frames
stay encrypted under a key derived from the note's own, which the server never
has.

The design and the reasons for it are in [server-design.md](server-design.md).
Running one is covered in the [self-hosting quick start](../self-hosting.md).

## How this shapes testing

The layering maps directly onto the [test tiers](e2e/strategy.md): pure logic is
unit-tested (T1); the mock store lets Playwright exercise the whole UI without
a backend (T2); the real IPC + SQLite + restart path needs the packaged binary
(T3); and sync/sharing/live-collab convergence needs two real clients plus the
backend stack (T4). See [e2e-tests/README.md](../../e2e-tests/README.md) to run
them.
