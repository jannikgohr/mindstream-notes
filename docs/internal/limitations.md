# Known limitations: implementation notes

The code behind each entry in [Known limitations](../known-limitations.md),
plus the limitations only people working on the code run into. Each entry
says whether it is **by design**, a **known limitation** or **planned**, and
points at the code that owns the behaviour, so a by-design trade-off is not
"fixed" by accident.

The end-to-end coverage for these surfaces is laid out in the
[test strategy](e2e/strategy.md) and catalogued in the
[test flows](e2e/flows.md). To run the suites, see
[e2e-tests/README.md](../../e2e-tests/README.md).

---

## Note history & version restore

### Restore is not transactional under live collaboration — _known limitation_

A version restore is expressed as a **destructive "clear-all + re-add" of fresh
CRDT ops** on the shared document, the same way for every note kind that is
co-edited live:

| Kind     | Restore mechanism                                                | File                         |
| -------- | ---------------------------------------------------------------- | ---------------------------- |
| Markdown | `collabService.applyTemplate` replaces the whole doc             | `NoteEditor.svelte`          |
| Freeform | `replaceSceneInYDoc` deletes every key then re-sets the snapshot | `freeform/excalidraw-yjs.ts` |
| PDF      | `yDoc.transact(replace…, HISTORY_RESTORE_ORIGIN)`                | `PdfNoteViewer.svelte`       |
| Ink      | `doc.clearAll()` + `doc.addStrokes(snapshot)`                    | `InkWebNoteEditor.svelte`    |
| Kanban   | `writeBoardToYDoc(…, KANBAN_RESTORE_ORIGIN)` rewrites the board  | `KanbanNoteEditor.svelte`    |

Plugin documents such as Typst are not co-edited live. Their restore replaces
the source text and saves it (`PluginDocumentNoteEditor.svelte`), so this
limitation does not apply to them.

Because it mutates the shared Yjs doc, the restore propagates live to every
connected peer — that part is intended. The limitation is the **merge
semantics**: a restore is roughly _last-writer-wins at whole-document scope_,
resolved per-field by the CRDT. Concretely:

- A collaborator's element/stroke added concurrently (not yet seen by the
  restorer) is **not** in the restorer's delete set, so it survives the restore
  as an orphan — you get the restored scene _plus_ stray content.
- For markdown, a paused/disconnected peer's concurrent text edit **survives**
  the restore the same way: the restore only deletes the range the restorer
  diffed (`minimalDocDiff`), and an unseen concurrent insert was never in it.
  You get the restored body _plus_ that edit.

It always converges (no divergence/corruption), but it is not a clean
transactional swap.

A restore asks for confirmation when other people are connected
(`peerCount()` on the `NoteHistoryApi` bridge in `note-history-bridge.svelte.ts`,
checked in `NoteHistorySection.applyRestore`). Only markdown (`NoteEditor`) and
PDF (`PdfNoteViewer`) register `peerCount` so far. Kanban, ink and freeform fall
back to `0` and restore over collaborators without asking. Kanban uses the same
`CollabProvider` as markdown and only has to register it; ink and freeform need
presence plumbed from `InkWebCollabProvider` and `ExcalidrawRoomClient` into the
bridge. This is _planned_.

### History is per-device, not synced — _by design_

The `note_versions` table is **local and never synced** (see the
module header in `src-tauri/storage-core/src/history.rs`). A restore re-expresses content
as new ops, so the _content_ converges across devices — but the **timeline**
(the `reverted` entries, the pre-restore checkpoints, the Undo affordance)
exists only on the device that performed the action. A second device sees only
that the content changed.

Implication: do not promise a global "this note was restored on {date} by
{user}" audit trail. There isn't one, by design.

Each version records its `origin`, `local` or `remote`. A pull records what it
changed as a `remote` version (`history::before_pull`/`after_pull`), in the
commit that writes the note, but only when the note had nothing saved since its
last version, nor while the pull was under way (`change_seq`); otherwise the
editor's next capture takes the change along as `local`. A version that cannot
be written does not keep the note out: the pull writes it without one. The same happens when a pull
keeps a Markdown note's local body over a merged state (both sides edited, the
local side unpushed): nothing renders the merge until an editor saves the
note again, so the pull records nothing and the merge lands in the next
`local` version. Editors mark a capture
`remote` only when every change since the last one came from a peer or a
sync merge. Drawing canvases take live peer edits through Excalidraw's own
scene, which reaches the Yjs doc as a local write, so those count as `local`.

### The "Undo restore" affordance is local and ephemeral — _by design_

After a restore, the one-click Undo is held in the per-note bridge store
(`note-history-bridge.svelte.ts`, `noteRestoreUndo`) on the device that
restored. It is not synced, and it is cleared on app reload. It persists across
panel remounts (so a tree/sync refresh a few seconds after the restore's save
doesn't wipe it mid-view), but it is not durable state. Undo itself re-applies
the pre-restore body as another normal restore, so it is collab- and sync-safe.

### Binary checkpoint does a UI-thread encode on explicit restore — _known limitation_

The frequent **automatic** history capture for freeform/ink/PDF runs off the
UI thread (the backend reads saved `yrs_state` via
`capture_current_note_version`). But the **pre-restore checkpoint and the Undo
payload** come from `bridge.currentSnapshot()`, which encodes the live Yjs doc
on the UI thread. This runs only on an explicit user restore (infrequent), not
the hot autosave path — but a very large canvas may show a brief hitch at the
moment of restore.

### Editor undo never reverts a restore — _by design_

`Ctrl+Z` reverts only granular edits (a keystroke, a stroke, an annotation). A
version restore is **never** placed on the editor's native undo stack on any
kind: markdown and freeform don't put it there; PDF uses `HISTORY_RESTORE_ORIGIN` which
the `UndoManager` doesn't track; ink calls `InkDocument.resetUndoHistory()`
after a restore. Undoing a restore goes through History / the Undo affordance,
not `Ctrl+Z`. Documented here so it isn't "fixed" back into the undo stack.

---

## Sync & sharing

### A remote delete never destroys an unpushed local edit — _by design_

When a pull delivers the delete of an item whose row here has unpushed edits
(`rev > pushed_rev`, or for a folder anything under it), the row is kept
(`apply_remote_delete` in `src-tauri/sync-core/src/sync/claim.rs`). What happens next
depends on what the deleted revision says, in its encrypted metadata, became
of the row:

- **Moved** to an item of a space this device has and may write: the row
  waits for that item (`claim = 'awaiting'`) and is taken over by it, its
  edits merged into the note. A clean row is deleted instead, and the item
  makes it again.
- **Moved** to a space this device does not have, such as the owner's vault:
  the row waits one sync (`claim = 'grace'`), for the move to be carried on
  into a space it has. An item that came from the one the row waits for
  takes it over. Otherwise the row gives up as a move (below). That includes
  a move carried on and then deleted for good before this device saw it:
  the delete does not tie itself to the item the row waits for, so the edit
  is kept as a copy even when the delete came after it — _known
  limitation_. Deleted revisions already carry `came_from` in their
  metadata (`ItemMeta`) for a later version to close this. Nothing reads it
  yet.
- **Deleted for good**: for a note, the edit wins over the delete, in every
  space. The note goes up again under its id (`give_up` with
  `Lost::Deleted`). A folder stays deleted, see below.
- **Moved where this device cannot follow**: into a folder this account can
  only read, under `grace` for a sync, or `awaiting` for three syncs with no
  item coming. The id went with the item, so a note is kept as a conflict
  copy (below). A folder goes up again in the vault and in a folder this
  account shares. In one shared with this account, its changed notes go to
  the vault.

While a row waits, nothing of it and nothing under it is sent.

A **clean** row, one with nothing to push, is still a real delete, with one
exception: a clean **asset** that a note on this device still shows, from its
body or the live part of its Yjs state, is kept and re-uploaded the same way
(`delete_asset` in `src-tauri/sync-core/src/sync/claim.rs`). That note becomes its owner: other devices skip
an asset whose owner they do not have, and the note that created it may be
deleted later. The device that sent the delete judged from its
own copy of the note, which can lag. History doesn't count as a reference here:
it is per-device, and counting it would bring back images that were removed on
purpose. A device on an older version that keeps deleting such an asset gets it
re-uploaded after each of its deletes until it updates. **Signatures** are
excluded: they hard-delete on a remote delete whatever they hold.

Known asymmetry: note bodies are CRDT-merged, but note/folder _metadata_
(title, parent, trash, rename) is last-write-wins — preserved when unsent, but
not merged. A concurrent offline rename on two devices resolves last-writer-wins,
not by combining. A plugin's data write is not a change of the metadata: a note
whose only unsent changes are data writes takes the name and place a pull
brings (`notes.data_rev`). Any other unsent change, a body edit included, keeps
the local name and place over a rename pulled meanwhile. A later move pulled
meanwhile still places the row: it takes that move's folder, position and
trash state together, as trashing is a move.

### Moves between spaces are linked end to end — _by design_

A note or folder that moves between the vault and a shared folder, or between
two shared folders, is deleted in one collection and made in the other in one
request (`push::send`, server `move_items`). The deleted revision's metadata
says which item the row went on as, and the new item says which one it came
from. A device takes a row over for an item of another space only when both
say so, see `sync::claim`. An item forged in a shared folder under the id of
a note it names gets nothing.

- **A move takes in what it has not seen.** The delete names the revision the
  device last merged (the `etag` of the item, `retiring` in `sync_items`). A pull that brings a newer one
  merges it into the moved row (`absorb_retired_note`), and the delete then
  names that. A move whose item changed between the pull and the push is
  refused by the server and waits for the next sync. So does one whose old
  space cannot be written to just then.
- **A move out and back before a sync keeps the item.** The row takes its
  queued item back (`take_back_left_items`) instead of making a new one.
- **The later of two moves wins.** Two devices that move one row while apart
  both start from the same item. The second to sync finds it gone and goes by
  the order the moves carry (`mindstream_storage_core::moves`): the time of
  the row's own last move, then the carries since. A move is stamped no
  earlier than a millisecond after the one the device knew, so a move made
  knowing of another wins whatever the clocks say. When the other move wins,
  the row waits for its item. When this one does, it goes on from where the
  other put the row: the push deletes that item instead. Nothing is copied.
  - A pulled order is bounded before it is kept (`MoveKey::pulled`): nothing
    below zero, and a move dated more than a day past this device's clock
    counts as one a day ahead. A forged date wins over moves made apart for
    that day at most, and a device whose clock runs further ahead loses that
    much of its lead. Its own row keeps the date it made, so a move another
    device makes after pulling from it can still rank below that, and an
    unsent change there can take the row back — _known limitation_. The
    bound is taken at each pull, so a full pull again (after signing in
    again, say) gives a forged date another day, and the carry counts are
    capped but not dated: a forged carry wins over later carries of that row
    until the row itself is moved — _known limitation_.
  - Moving inside a space, trashing and restoring count as moves of the row.
    A note filed elsewhere or trashed on one device stays when another moves
    the folder it was in without having seen that.
  - A move of the row wins over a folder that carried it without knowing. A
    carry made knowing of another wins over it. Of two made apart the one by
    the nearer folder wins, then the later.
  - A row ends up in the space its folder is in, when it was in the folder
    before the folder moved: by a move made on this device, or one pulled
    as a linked move. It follows as a carry (`follow_parent_space`). A
    trashed one goes to the top of its own space instead.
  - A pulled item names a folder of its own space only
    (`resolve_parent_id`). One that names a folder of another space sits at
    the top of its own space, on every device, and its item stays as its
    author wrote it: no device sends a correction. Otherwise a member of a
    shared folder who knows the id of a folder in someone's vault could file
    notes and folders into that vault, and they would leave the share for
    everyone. Two exceptions. The top folder of a share keeps a parent in
    another space on the owner's devices only. And a folder this device
    moved out of the row's space and has not sent yet takes what arrives for
    it there, as the move would have had the row been here: a member's note
    filed into a folder in the few seconds while its owner takes it out of
    the share goes along — _known limitation_.
  - A delete for good is a move that ends nowhere. A folder's always wins
    over a carry, in either sync order, and the copy that carry made is
    deleted too, by whichever device sees both. A note's wins over a carry
    that did not know of it, unless the note was changed after the delete,
    by the two devices' clocks: it stays in the space the carry took it to,
    at the top if its folder went.
  - A note that only one device knew was in the folder goes along when the
    folder's item takes the folder over here.
- **The account's vault is believed on its own.** A shared folder that was
  deleted (stop sharing, say) cannot show its deletes any more. An item of the
  vault, which only this account writes, that came from the item a move here
  starts from meets that move by the same order.
- **Signing out keeps what a move needs.** Queued deletes, the items of
  shared folders' rows and, for a vault row, the item it was survive a
  sign-out (`auth::reset_sync_cursors`). A move made before it still goes
  up, and one another device made meanwhile is still followed.
- **One end is not enough to delete.** A delete this device sends because a
  move or a delete for good won here names an item the other device made. It
  waits until that item has been pulled and says it is the same row.
- A member who moves a note out of a shared folder into its own vault while
  the owner moved it somewhere the member cannot see keeps a copy of its own
  — _known limitation_. Both are the note under the same id in two accounts.
- A move that went where a device cannot see and is carried on more than
  one space further before that device syncs is not followed. The device's
  edit is kept as a copy — _known limitation_.

### An item that does not read is set aside — _by design_

A pulled item that fails to read is recorded in `quarantine` (space, uid,
revision, reason, kind) and the pull goes on and saves its cursor past it
(`src-tauri/sync-core/src/sync/quarantine.rs`, `Applier::apply` in `pull.rs`). Reading
is one step before anything touches a row, `quarantine::read`, and its
failures are the reasons stored:

- `key`: the item's own key does not open with the collection key. The fork's
  `ItemManager::list`, `fetch_multi`, `fetch_updates` and `item_revisions`
  leave such an item out of `data()` and name it in `unreadable()` instead of
  failing the answer. The key is fixed when the item is made, so no revision
  of it ever reads, and it never names a row this device has.
- `meta`: the metadata does not verify, decrypt or decode as `ItemMeta`. A
  move's `order` of the wrong shape lands here too, rather than reading as a
  delete for good.
- `kind`: the metadata names no item type at all. One that names a type this
  app does not know is not set aside, see below.
- `content`: the content does not verify or decrypt.
- `payload`: the content decrypts and does not decode as its kind's payload.

What fails for the whole space keeps failing the sync as before: the
collection key, the transport, the session, a newer format (`format.rs`) and
local database errors. A space whose collection key opened cannot give
per-item key failures for every item by accident, since an item key without its
own `encryption_key` is derived and cannot fail.

- **The row stays as it was.** Nothing is written to it, and it is not marked
  for a push. A local edit goes up as usual: a push builds on the server's
  current revision (`fetch_existing`), so it writes over the one that does not
  read, and `acknowledge_push` ends the entry. `refetch_and_remerge` treats a
  revision that does not read like a deleted one on a conflict.
- **A later revision is read again.** It comes with the next pull because the
  server lists it past the cursor. One that reads ends the entry, one that
  does not updates it. Nothing retries an unchanged item: a newer app that
  could read it finds it only through a pull from the start, which clears the
  space's entries first. Signing out clears every entry with the cursors.
- **Moves.** A delete whose metadata does not read gives no `moved_to`, so the
  item where the row went cannot be checked against it. That item takes the
  row anyway when it names the row's own live item as `came_from`
  (`quarantine::source_set_aside`, called from `claim::may_write`): only
  someone who may write where the row was can have deleted it there, and they
  could have named the item themselves. A move this device has queued from
  that same item meets the arriving item as it meets one of the vault
  (`claim::pending_source`): the item stands for the move the delete could
  not describe, and the later of the two by `MoveKey` wins, so a note ends in
  one place on every device whichever syncs first. A device that missed both
  moves follows the chain: a readable delete that came from the row's own
  item (the `came_from` every revision's metadata carries), says it was the
  row and went on puts a row whose own item was deleted unreadably into the
  usual wait for where it went, whichever of the two deletes comes first
  (`quarantine::left_unreadably` in `claim::deleted_item`,
  `claim::follow_missed_move` from `quarantine::set_aside`). `moves_seen`
  keeps such a delete past the sync while the row is still at home in the
  item it came from, since its own delete may come later. The queued move
  waits until a sync that began after the delete was met has pulled every
  space, since the list of spaces the meeting sync pulled may predate the
  item the delete went with. With no such item it then goes up as a new item
  that came from the deleted one (`push::origins`). A delete for good queued
  for it is dropped.
  When the item a row waits for does not read, the row goes there as it is,
  at the top of that space and without being pushed
  (`quarantine::arrive_where_awaited`, run after `settle_held`), instead of
  giving up and being deleted while clean. A later move of this device that
  would go on from such an item gives way to it the same way: the item cannot
  say it is the row, and deleting it on the word of one end is what that rule
  prevents. Here the earlier move wins — _by design_. A delete that does not
  read and that no item follows leaves the row where it was, marked.
- **Recovery** (`quarantine_find_readable`, `quarantine_restore`) walks the
  item's revisions newest first, at most 500, and offers the first one that
  reads and is not a delete. Putting it back writes its metadata and content
  as a new revision on top of the current one, and only if it is still the
  newest that reads. A member who may only read the folder is not offered it
  and the command refuses. The UI marks the item's row, an attachment's note,
  or the nearest closed folder above it; an item without a row is marked on
  the shared folder's top, and in the vault only the notification lists it
  (`src/lib/sync/quarantine-markers.ts`).
- **Backups** leave `quarantine` out and clear the cursor of each space that
  had entries, and the account cursor, so a restored vault pulls those spaces
  from the start (`backup::leave_device_secrets_out`).

### An item of a kind this app does not know is passed over — _by design_

An item whose metadata names a type this app does not know comes from a
later version that added a kind of item. The pull passes it over without a
word, its deletes too: no `quarantine` entry, no notice, and it never pushes
or deletes such an item (`sync::later_kinds`, called from `Applier::kind` in
`pull.rs`). Only the type has to read; the rest of that metadata is the
later version's to define. #206 set such an item aside like one that does
not read, which would have put a warning on every device of an older version
for as long as the item existed. That was reversed before 0.5.0 for forward
compatibility: every kind of item a later version adds relies on older apps
passing it over.

The space records the types it passed over (`spaces.passed_over`). A version
that knows one of them pulls that space from the start at its first sync
(`later_kinds::known_now`), which brings the items an unchanged cursor would
never list again. A pull from the start clears the record first and writes
again what it still passes over.

### A note's id never changes; an edit to a note moved out of reach is kept as a copy — _by design_

Links and open editors name notes by id, so a note keeps its id for good. A
row that lost its item for good while it held unsent changes goes up again
under its id, in the vault and in every shared folder, the member's too: the
edit wins over the delete, and the note comes back for everyone. The
deleter's devices have no row under the id any more, so the new item makes
it again. A device that joins later pulls the old item's delete and the new
item; the delete names no live item there, so the note stays.

A note moved where this device cannot follow is not pulled back by an
unsent edit. Under its id the row would go up as an item that the devices of
whoever moved it refuse, one id in two spaces. So the edit is kept as a
conflict copy where the note was (`claim::keep_as_copy`), titled
`<title> (conflict, <date of the edit>)`, at the top of its space if its
folder left. The copy's id is derived from the note's id and body
(`notes::copy_id`), so two devices holding the same leftover make the same
copy, and a device that sees it later finds it. Its attachments keep their
ids, in the copy's space. Each device still uploads its own item for it, which one
row takes in turn — _known limitation_, as for import copies. Links to the
old id do not follow, and read as unknown here (see below).

Which of the two happened is read from the deleted item's metadata: a move
names where the row went (`ItemMeta::moved_to`), a delete for good does not.
When a device cannot tell (`grace` or `awaiting` ran out, or the awaited
item's delete names another row) it is treated as a move: reviving an id
that lives elsewhere is the worse mistake. A reader that wants to tell
"deleted here" from "moved out of this space" for an id has the same
evidence: the space's deleted item with `row` = the id, and `moved_to` set
or not. A note revived under its id has a live item in that space again,
which comes first.

- **The open editor carries on in the copy.** `SyncCompletedEvent` lists
  `notes_replaced` (old and new id). From the moment it arrives a save under
  the old id goes to the copy (`notes/replaced-ids.ts`, in memory), every
  editor is saved, and then the desktop tab, a note window and the phone's
  editor move to the copy with a notice (`sync/replaced-notes.ts`). The copy
  holds the note's Yjs state, so the save merges into it. The browser build
  has no sync yet.
- **Notes never sent stay.** A folder carried into a folder this account can
  only read leaves behind the notes in it that never went up. Nobody else
  has their ids, so they keep them, at the top of their own space
  (`claim::stay_behind`).
- **Read-only members** hold no unsent changes: a pull of a folder they can
  only read first drops what is unsent there
  (`discard_read_only_scope_edits`).
- **Placement follows the space.** A note or folder that another space takes
  over gets its parent from the incoming item, even with unpushed changes,
  when that folder is in the same space. Its old parent belongs to the space
  it left. A name changed here is still kept.

### An attachment's id never changes; each space holds its own copy — _by design_

Notes name an attachment by id inside their text, their Yjs state and their
history, so the id stays for good, as a note's does. `assets` is keyed by
(space, id): the same id can be a row of the vault and of a shared folder,
each its own server item encrypted for its space. Nothing in a note is ever
rewritten, so an open editor, a collaboration room and two devices editing
the same text see the same ids throughout.

- **A note finds an attachment in its own space.** The webview fetches
  `mindstream://localhost/<note id>/<asset id>` (`serve_asset_bytes`), and
  every command that reads one takes the note (`assets::load_for_note`). An
  id the note's space does not have shows nothing, and gets no `asset_refs`
  row. Only a move copies anything across spaces. Before this, a member of a
  shared folder who knew the id of one of your vault attachments could write
  it into a shared note: the pull added the reference, and on unreleased
  0.5 `bring_attachments_along` then copied the vault blob into the share. In
  0.4 the same reference copied it when you moved that note into another
  shared folder.
- **A move takes its attachments along** (`sharing::rehome_assets_for_notes`),
  before the notes change space. One the target has already stays as it is.
  One that no note staying behind shows moves, or goes if the target had it;
  otherwise it is copied under the same id. A note that waits for its new
  space's item (`claim`) copies its attachments ahead and keeps its own until
  the item takes it over, which then lets them go. A note taken over by an
  item of another space brings its attachments along the same way, but not
  into a folder this account can only read: whoever moved it there put them
  up.
- **Two devices that copy the same attachment** into a space, as both do when
  they follow one move, put it up under the same item: its first item in a
  space has a uid named after its id (`push::first_uploads`), so the server
  takes the first and the other device gets it from the next pull. An
  attachment that has two items anyway (put up before it was named) keeps the
  smaller uid on every device, and the other is deleted
  (`apply_asset_payload`).
- **A revision of a note this device already moved** brings what it shows
  from the space it came from (`bring_shown_assets`). An image that revision
  added whose bytes arrive after it is skipped here, as before: its note is
  no longer in that space. It shows once the device that added it learns of
  the move and puts it up in the note's new space — _known limitation_.
- Dedup by content hash stays inside one space (`find_asset_in_scope`), and
  `pdf_page_text` is per space too.

### Losing a shared folder keeps unpushed work — _by design_

- **Stop sharing syncs first.** `stop_sharing_collection` runs a sync and then
  pulls the folder once more (`pull_shared_folder`), and fails when either
  does: a sync alone does not fail for one folder it could not pull. Deleting
  the collection deletes whatever was not pulled. A second sync right after
  pushes the vault copies. A member's push that lands between that last pull
  and the delete is still lost.
- **The owner's other devices follow.** A device that finds a collection it
  shares gone releases the rows to the vault (`release_owned_scope`), where the
  copies of the device that stopped sharing claim them by id and its own
  unpushed edits merge in.
- **A member keeps what never synced.** When a folder is taken away (sharing
  stopped, member removed, folder deleted), notes with changes to push move to the
  top of the member's vault before the purge (`keep_unpushed_notes`), as new
  rows: under its old id a kept note would block the shared one if the folder
  came back. A kept note holds the whole note, the owner's text included: the
  member could already read it. Leaving a folder keeps nothing, and neither does a
  downgrade to Can view, which still discards the member's unpushed edits.
- **A deleted folder stays deleted, and takes no note with it.** A folder
  deleted for good goes on every device, whatever this one did to it or in
  it since: nothing revives it, puts it up again or keeps it for later.
  Deleting a folder's row deletes the rows in it, so what is directly in it
  first goes to the top of its own space, as it is (`claim::drop_folder`),
  and meets its own delete there: the deleting device sends one for every
  row in the folder that it knew. A note with changes to push goes up from
  the top. A row nobody deleted, such as a subfolder made elsewhere after
  the deleting device last synced, or a note kept for an edit made after
  the delete, stays at the top, where a device that never had the folder
  puts it too. A folder rename not sent yet goes with the folder. The top
  of a share is the exception, having no top to go to: deleted for good
  while it holds changes to push, it goes up again with them. A folder
  shared on one device while another deleted it for good stays as the share
  when the sharing device syncs second, or when the deleting device pulls
  the share before the vault's delete. Otherwise the delete wins and the
  share's top goes — _known limitation_. A move out of reach of a folder shared with
  this account sends its changed notes to the vault, as below. If the delete was half of a move, the folder's copy in the other
  space claims the row, and what was made in it and never went up follows
  it there (`apply_folder_payload`).

### The trash is a mark on the row — _by design_

- **Trashing leaves a row where it is.** It sets `trashed_at`. What is in a
  trashed folder is in the trash through it (`active_notes`), so restoring the
  folder brings back what it hid and nothing that was trashed on its own. A
  trashed row in a shared folder stays in that folder and syncs there, and its
  members see it in their trash.
- **Restore leaves it where it is too.** A row whose folder is gone, in the
  trash or in another space goes to the top of its own space: the root for the
  vault, the shared folder for a share (`tree_batch::restore_row`). It never
  changes space.
- **Only the owner purges a shared folder's trash.** Empty Trash and the
  retention sweep purge in the vault and in folders this account shares
  (`trash::purge_before`). A member's trashed rows in someone else's folder
  stay marked until the owner's devices purge them. Delete Permanently on one
  row still works for anyone who can write to it. Sharing a folder takes its
  trashed notes along, and the share dialog says how many.
- **The trash has two tabs.** Mine holds the vault's rows and those in
  folders this account shares; Shared holds rows in folders others share with
  it and has no Empty Trash. A row goes by its own space (`space_id` on the
  tree's summaries), as the purge does, not by the folder it is shown in. The
  same space decides whether Restore and Delete Permanently are offered, and
  the Empty Trash count comes from the backend (`trash_counts`).

### A link tells a deleted note from one it cannot see — _by design_

A note link names its note by id, and links may cross spaces, so a link can
name a note this account has no access to. Each device keeps the ids of notes
deleted for good (`deleted_notes`): its own deletes, and every delete for good
a pull sees. The server keeps a deleted item until its whole collection goes,
and the item's encrypted metadata names the note (`ItemMeta.row`), so a device
that joins a space later learns the record on its first pull. No wire change
and no server list: the server sees items, not notes, and a plain list of
note ids would let it follow a note across moves and spaces. The editor marks
a link as in the trash, deleted, or unknown (`noteLinkTarget`).

- **A live note wins, and ends its record.** A link reads as its note, then
  the trash, then a record, then unknown. A delete for good of a note an
  unsent edit kept here is not recorded. A note row that comes back, revived
  by an edit, moved back or restored from a backup, removes every record of
  its id (trigger `notes_undeleted`). A move out of a space removes that
  space's earlier record of the note, since the note lived on after it: a
  device that joins later and pulls a delete for good, then the revived
  note's move out, does not read it as deleted.
- **A move is not a delete.** A deleted item whose metadata says `moved_to`
  is recorded nowhere. A link to a note moved out of reach reads as unknown,
  so to the reader it looks the same as a note they never had access to. A
  separate "moved away" state was left out: it could not say whether the
  reader could ever open the note, and after a move the old link never leads
  to the conflict copy. The deleted items still carry `moved_to`, so it can
  be added later without a format change.
- **Unknown is two cases.** A note in a space this device does not have, and
  a note deleted in such a space, look the same. The tooltip is worded to be
  true of both.
- **Each space keeps its own records.** A record is keyed by space and id, so
  one space never overwrites or removes another's. Leaving a shared folder
  drops its records, and links into it read as unknown. A link does not say
  which space its note was in, so a record in any space this device has
  counts.
- **A member can forge a record** — _accepted_. A member with write access
  can create an item naming any note in its metadata and delete it, and every
  reader of that folder records the note as deleted. Since a live note wins,
  the worst is a deleted mark on a link that should read as unknown, from
  someone already trusted to delete real notes there. Recording only ids this
  device once saw live would stop that, and would also keep a device that
  joins later from learning earlier deletes, so it is not done.
- **A shared space keeps its latest 10,000.** A member could also fill the
  table. Each sync trims every shared space to its latest records
  (`deleted_notes::SHARED_CAP`); a record that goes only makes its links read
  as unknown. The vault's records are this account's own and have no cap.
- **The editor asks only about its links.** The ids come one note's links at
  a time (`deleted_notes_among`), never as the whole record.
- **What drops records.** Trimming, leaving a space, an owner deleting a
  shared folder (the server drops its items), and a deleted item that does
  not read (set aside, see above). Each makes its links read as unknown. A
  pull from the start lists every deleted item again and rebuilds the
  record. A backup holds the table; after a restore the next pull goes on
  from the backup's cursor and adds what was deleted since.
  Another account signing in on this device starts without the last
  account's records, as does a backup restored into another account
  (`sync_items::forget_account`).
- **The server does not limit how many items a member creates and deletes.**
  Only the owner's storage plan bounds it. That is a server question for all
  items, outside this record.

### A save names the revision it was made from — _by design_

A sync can change a note while an editor has it open. An editor that then
saves what it loaded would write old content over the other device's edit.
So `Note.revision` (the row's `change_seq`) goes back with the save as
`UpdateNote.base_revision`, and `notes::update` acts on a mismatch:

- **A state is merged** with the stored one (`yrs_doc::merge_remote`). The
  response carries the merged state, and the Markdown editor applies it before
  it counts its document as made from the new revision.
- **A body alone is refused** with the reason `stale_note`. The plugin document
  editor loads the note, puts its unsaved edits back on top
  (`rebaseText` in `src/lib/notes/remote-change.ts`) and saves again.
- **Without a revision the save replaces**, as imports and the history restore
  of other kinds do.

Editors hear of a sync's changes through `onRemoteNoteChange` in the same
file. A new editor has to subscribe: without it, it shows stale content until
it is reopened. The Markdown, Kanban and drawing editors send their revision
and take a merged state back through `takeInSaved`. The ink and PDF editors
send none: their state saves always merge, in `save_yrs_state`.

`rebaseText` is a three-way merge by lines. Edits to different lines both
apply. Where both sides changed the same line, both versions are kept, so a
concurrent edit of one line shows up twice and is never dropped. The same
happens to a line one side deleted next to a line the other side changed.

### A note's rendered body can lag its content after concurrent edits — _known limitation_

When two devices edit a Markdown note offline, the merged Yjs state is right but
`notes.body` keeps one device's rendering until an editor saves the note again.
Search and previews read `body`; attachment checks also read the live Yjs state.
The rules and why Rust can't re-render are in
[markdown-editor.md](markdown-editor.md#sync-and-a-lagging-body).

### Edits that can't merge go into a conflict copy — _by design_

A note's kind names the shape of its state: the editor's fragment for
Markdown ([markdown-editor.md](markdown-editor.md)), a Y.Text `body` for plugin
documents, the editor's own document for the other kinds. A pull can't merge a
Markdown row with unsent edits and no state yet with a fragment, or a plugin document
both sides changed. `apply_note_payload` then copies the row into a new note
(`keep_conflict_copy`, in the pull's transaction) and the original takes the
remote state and body. The original's label becomes the remote one, so a later
pull of the same version merges and copies nothing.

- **A Markdown note without a state is its body.** No editor has opened it yet
  (a new or imported note). Its body cannot be merged with another device's
  fragment, so an edit to it that differs from the pulled body is copied.
  Whether a copy is needed is judged by the body for Markdown and by the state
  for the other kinds (`contains_state`).
- **A Markdown note with a state takes no body alone.** `notes::update`
  refuses it with `markdown_state_required`. A body-only save used to write a
  Y.Text next to the fragment, and after the next push the editor opened the
  fragment's older text over the saved body.
- **Plugin documents that both sides changed are copied.** Their editor shows
  only the body, and the state mirrors it, so a merge would hide one side's
  text in the state until the next save deleted it. Both states must hold
  updates the other lacks (`both_edited_plugin_document`). A device's own push
  coming back fails that test and merges.
- **A pull that brings nothing new copies nothing.** When the local state holds
  every update of the pulled one (`holds_remote`), as when a device's own
  earlier push comes back after a later save, the row keeps its state.
- **Read-only shares make no copy.** The server copy is the only one kept.
- **The copy is an ordinary note** (`note_<uuid>`), so a copy of a demo note can
  be shared. Its title suffix is English whatever the app's language.
- **A newer app's payloads never reach this one.** Items carry no format of
  their own. Each space has one on the server, an app older than a space stops
  syncing that space, and the server refuses its writes there
  ([server-design.md](server-design.md#formats)).

### Demo and seed notes are separate on every device — _by design_

The welcome notes setup can add, and the notes a dev build or a browser vault
starts with, are ordinary notes with random ids
(`src-tauri/storage-core/src/demo_notes.rs`). Two devices of one account that
each add them hold two copies after a sync, like any two notes with the same
text. Delete the copy you don't want. Nothing ties a copy to the text it came
from, so an app update never changes one, and it can be shared and moved like
any note.

## Persistence & backend

### A vault from another version of the app — _known limitation_

A vault written before the schema baseline is moved aside as
`mindstream-obsolete-<time>-<uuid>.db`, and the fresh database that replaces it
imports it (`storage-core/src/old_vault.rs`, user docs in
[Moving to 0.5](../moving-to-0.5.md)). On the desktop the coordinator imports
every vault in the index before it launches the first worker
(`old_vault::import_all`), and keeps the results in `old-vault-imports.json` in
the app root until a window shows them and the user dismisses them. It runs there, not in the first
worker, because a worker holding another vault's lock would make the
update-session restore fail to open that vault. It skips a vault another
process holds or one with a staged restore. Such a vault, and every vault on
Android, in the browser and in direct (unsupervised) mode, imports on its own
first open behind a screen. Only schemas 35 (v0.4.0) to 41 are read;
an older one is refused with the file left as it was. What the import leaves:

- Version history, sync state, share memberships, plugins, plugin settings, the
  custom dictionary and the handwriting recognizer choice are not imported.
- A Markdown note without an editor document (or with the old plain-text one)
  comes over as its body alone, so that no two devices build documents that
  merge into doubled text. Whether a Markdown state is an editor document is
  read from its bytes: 0.4 stamped `payload_schema` 2 on every push.
- Two devices can import different bodies for such a note (one had an unsynced
  edit). The import lists these notes in a local `old_vault_body_only` table,
  and the first pull of the note's item on a device that has not pushed it yet
  (`old_vault::first_meeting`, in `apply_at`) treats the pulled body as a
  second version, not an edit. The later `modified` keeps the note's id,
  with its time; on equal times the body that sorts later does. The note that
  keeps the id, whichever side's it is, takes both versions' tags and plugin
  data, which a 0.5 device may have added without changing `modified`. A
  different text in the other version becomes a conflict copy whose id is a
  hash of the note id and its body and whose title and times come from that
  version (`keep_import_copy`). The copy keeps that version's tags but no
  plugin data, so a plugin such as Journal finds its data on one note, not on
  both. Every device, whichever syncs first and
  including one that imports later, makes the same copy once. The copy is
  listed too, and a later device's copy gives way to the one already on the
  server, so a rename or edit made there stands, unless the copy was edited
  here first; then the two meet as versions. No wire field: each device only
  needs to know its own row came from the import. The cost: an edit made after
  the import but before the device's first sync counts as a difference too,
  and leaves a copy of the older text. A row stays listed until a pull reaches
  its item, so a device that pushed it, never pulled it back and then signed
  in to another account that holds the same id treats that account's copy the
  same way. Not covered: a device that imports text the server already has as
  a copy, but with a later time than that copy, promotes it and leaves the old
  copy too.
- Two devices whose first syncs overlap (both pull before either pushes) would
  each upload an item for every imported row: one row per id on every device,
  but each row twice on the server for good, and a body-only note taking the
  later upload. So the import lists every row it brought over
  (`old_vault_rows`) until the row meets a server item (`sync_items::set_live`
  calls `old_vault::met_server`). A listed row goes up the first time under a
  uid derived from the row and the vault collection's key
  (`ItemManager::named_uid`, so the server cannot derive it), the same on
  every device (`first_uploads` in `sync-core/src/sync/push.rs`). A push that finds the
  item there already leaves the row to the next pull, and one that finds it
  deleted (another device put it up and deleted it) takes the next name,
  `1:kind:id` and so on; a push that loses the race inside its own request is
  refused (`taken_first`), and that kind's push runs again, which then finds
  those items. Rows made after the import get random uids as before.
  The import leaves every row unsent, but a listed row's metadata is a
  version, not an edit. A row has one `modified` for a rename and a move
  alike, so the import also keeps each note's and folder's name and place
  (folder, position, trash) as it brought them, with its `modified`
  (`old_vault_baseline`, deleted with the row's `old_vault_rows` entry in
  `met_server`). When the row's first pull meets the item, name and place are
  judged apart (`old_vault::kept_at_meeting`): a side changed one if it
  differs from the baseline. What only the item changed is taken and what
  only this device changed is kept, so a rename on one device and a move or
  trash on the other both stand, in either order. Where both changed it, the
  later change wins: the later move for the place, the later `modified` for
  the name. Where the devices imported different values (one had not synced
  under 0.4), the item's value wins only if its `modified` is later than the
  baseline's or its move came after the import, the rule for two versions.
  Not covered: a device holding the older 0.4 name that moves the row after
  its import has the later `modified`, so its older name can win. A body-only
  note's first meeting (above) picks the text and the id, then takes name and
  place the same way.
  A row that keeps something of its own takes the later of the two
  `modified` and goes up. Where the note or folder as that pull leaves it
  holds nothing the item lacks, it counts as sent (`holds_nothing_new` in
  `sync-core/src/sync/apply/notes.rs` and `folders.rs`). The table costs one
  row per imported note and folder (two ids, a name, three integers) until
  the row meets its item; a device that never syncs keeps it. No wire field.
  A database imported by a 0.5 build from before the baseline has no table
  and keeps the older rule: the item's name, place and times stand if its
  `modified` is later, and a row whose move here is later than the item's
  keeps its place and takes the rest. There a move here made after a rename
  there loses the rename, and a body-only note takes the whole later version.
- A folder shared under 0.4 comes over as a private copy on the owner's device
  and on each member's, under the same ids. The import lists the rows of each
  such copy in a local `old_vault_shared` table, with the folder they came
  from. When a shared folder's manifest names that folder as its top, and no
  other shared folder named it first (`old_vault::share_met`), its items take
  those rows from the vault (`Claim::Reshared` in `claim::may_write`, decided
  by `old_vault::reshared`) as long as each row is still in the vault and
  still inside that folder. Without this a member's device refuses them, as it
  refuses any item naming a row of another space. A taken row's vault item is
  queued for deletion, its attachments go with it, and the folder's name and
  place come from the owner. Notes meet as two versions: a body-only note as
  in the item above (`Meeting::Import`), editor documents merge, and anything
  else that cannot merge leaves the member's version as a copy
  (`keep_import_copy`, beside the note). A read-only member's different
  version goes to the top of their vault instead. Once a sync has pulled the
  space and retried what it held back, what is still in the vault inside the
  folder (rows written since the import, rows the owner no longer has) moves
  to the top of the vault, and the folder's rows are no longer listed
  (`old_vault::settle_share`). This runs before rows follow their folder's
  space (`follow_parent_space`), which would otherwise carry them into the
  share. On the owner's devices the list is dropped and
  the share's own moves carry the rows.
  Why a folder other than the one shared again cannot use this: the list holds
  only rows this device's own import brought from a folder shared under 0.4,
  the claim holds only while the row is in that folder, and only for the first
  shared folder the account accepted that names it. Anyone able to name the
  folder was in it under 0.4 and held its notes then; what they could gain is
  the member's later edits to those notes. Rows made since the import are
  never taken. Not covered: a row moved out of the folder before the share is
  refused like any other, so the member never sees the owner's version of it.
- A note's tags without an old `tags_state` come over as `note_tags` only.
  Every device turns such a list into the same state (`tags_crdt::init` gives
  each tag one insertion whose client id comes from the tag), so on the first
  pull both devices' lists merge, for an editor document as for a body-only
  note, and a tag removed on a device that synced earlier stays removed. Not
  covered: when one device's import held a `tags_state` and the other's did
  not, the stateless list's insertions are new to the server, and a tag
  removed before that meeting comes back.
- A failed import is tried again at every start until it succeeds, so a
  database that always fails shows its message every time.

**Release follow-up:** the import is carried for 0.5.x only. After that, delete
`storage-core/src/old_vault.rs` and its folder, the import branch of `apply_at`
with `keep_import_copy` in `sync-core/src/sync/apply/notes.rs`, `first_uploads` and
`create_item` in `sync-core/src/sync/push.rs` with the `is_new` check in
`refetch_and_remerge`, the `met_server` call in `set_live`, `old_vault::unmet` with
the `imported_unmet`, `kept` and `server_later` checks and `holds_nothing_new` in
`apply/notes.rs` and `apply/folders.rs`,
`src-tauri/src/old_vault.rs` with its folder and four commands, the
`import_all` call in `begin_host_startup`, `backup::restore_staged`, the staged-database step in
both `set_aside_obsolete` functions, `OldVaultImport.svelte` with
`api/old-vault.ts`, the browser `oldVaultPending`/`importOldVault` requests, the
`oldVault.*` strings, `Claim::Reshared` with `take_reshared` and its arms in
`sync-core/src/sync/apply/notes.rs` and `sync-core/src/sync/apply/folders.rs`, the `share_met`
call in `sync-core/src/sync/scopes.rs`, the `settle_share` loop in `sync-core/src/sync/mod.rs`,
the `share_pending_sql` check in `follow_parent_space`,
`sync-core/src/sync/tests/old_vault.rs`, the sync-lab scenarios `16-old-vault.ts` and
`20-old-vault-reshare.ts` with the `databases` option of their helpers, and
`docs/moving-to-0.5.md` with its links.

A vault written by a newer version is refused with a message to update the
app. On the desktop the vault's window process exits with that message in its
log, and the vault picker reports only that the vault did not open, as for any
database that fails to open.

### Single SQLite connection behind one mutex — _known limitation_

The whole app shares one `Mutex<Connection>` (`src-tauri/src/db/mod.rs`). History
capture does its CPU-heavy work (decompress / diff / compress / base64)
**off** that lock — read the dedup baseline under the lock, compute released,
re-acquire only to insert — but every DB operation still serializes on that one
connection. High-throughput workloads (vault scans, batch imports) can contend.
The module header documents the upgrade path (writer thread or `r2d2_sqlite`
pool) if this ever becomes a bottleneck.

---

## Import

The user-facing entries are in
[Known limitations](../known-limitations.md#import). Where each one lives:

- **Evernote links matched by title:** `rewrite_evernote_links` in
  `src-tauri/storage-core/src/import/links.rs`.
- **Obsidian note embeds become plain links:** the wikilink rewrite in
  `src-tauri/storage-core/src/import/links.rs`. **Canvas and Excalidraw files**
  are not Markdown, so the vault source never picks them up.
- **Duplicate attachments are not merged:** `idx_assets_scope_hash` is
  deliberately not unique. Notes name an attachment by id, so merging two rows
  would mean rewriting `asset:mindstream/<id>` URLs in note bodies, and a pull
  has to store both when two devices attached the same file offline (see the
  comment above the index in `src-tauri/storage-core/src/migrations.rs`).
- **Title links pick the most recently edited note:** `resolveNoteIdByTitle` in
  `src/lib/editor/plugins/prose/wikilink/note-resolve.ts`, which resolves a
  typed `[[Title]]` when it is clicked.
