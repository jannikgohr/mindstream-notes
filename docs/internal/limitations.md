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
editor's next capture takes the change along as `local`. Pulls less than 30
seconds after such a version go into it, since a device someone types on sends
every few seconds and each note keeps 200 versions. A version that cannot be
written does not keep the note out: the pull writes it without one. Editors
mark a capture `remote` only when every change since the last one came from a
peer or a sync merge. Drawing canvases take live peer edits through Excalidraw's own
scene, which reaches the Yjs doc as a local write, so those count as `local`.

A pull can also remove words that were saved here since the last version, as a
restore on another device does. No later version would have them, so the saved
text becomes a `local` version and what came a `remote` one after it
(`keep_overwritten`). In a live room the peer's update is there before the
pull, so the Markdown editor stores the same version when one deletes at least
10 characters typed here since the last (`src/lib/history/removed-text.ts`).
This covers text notes, for pulls also plugin documents. Drawings, handwriting,
PDFs and the room of a Folio note go without — _known limitation_.

### The "Undo restore" affordance is local and ephemeral — _by design_

After a restore, the one-click Undo is held in the per-note bridge store
(`note-history-bridge.svelte.ts`, `noteRestoreUndo`) on the device that
restored. It is not synced, and it is cleared on app reload. It persists across
panel remounts (so a tree/sync refresh a few seconds after the restore's save
doesn't wipe it mid-view), but it is not durable state. Undo itself re-applies
the pre-restore body as another normal restore, so it is collab- and sync-safe.
That also removes what arrived after the restore, so Undo captures a version
first, as a restore does. Neither goes on when that version cannot be stored
(`captureCheckpoint` in `NoteHistorySection.svelte`).

### Clearing a drawing keeps a version first — _by design_

An idle version is about three minutes behind, and clearing counts as the next
edit, so without a version of its own the clearing would lose what came since.
**Clear canvas** and **Clear handwritten note** therefore save the note, store
the saved state as an `edited` version and only then clear
(`captureThenClear` in `src/lib/history/capture-scheduler.ts`). When the save
or the version fails, nothing is cleared. What reaches the note between that
version and the clearing is cleared too and gets a version right after.

### Binary checkpoint does a UI-thread encode on explicit restore — _known limitation_

The frequent **automatic** history capture for freeform/ink/PDF runs off the
UI thread (the backend reads saved `yrs_state` via
`capture_current_note_version`). But the **pre-restore checkpoint and the Undo
payload** come from `bridge.currentSnapshot()`, which encodes the live Yjs doc
on the UI thread. This runs only on an explicit user restore (infrequent), not
the hot autosave path — but a very large canvas may show a brief hitch at the
moment of restore. Clearing a drawing encodes it the same way, to see whether it
changed while its version was stored.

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
(`apply_remote_delete` in `src-tauri/sync-core/src/sync/claim.rs`).

What the app or a plugin wrote by itself is not an edit
(`sync_items::EDITED`, told apart by `notes.data_rev`). A note whose only
unsent change is plugin data or text read from handwriting waits for a moved
item and merges into it. It does not bring back a note deleted for good, become
a conflict copy or stay when a shared folder is lost. That holds for plugin
data a click led to as well, such as **Remove plugin data**. Whatever an editor
saves is an edit, a plugin's own editor included, such as a moved Kanban card.

What happens to a kept row depends on what the deleted revision says, in its
encrypted metadata, became of it:

- **Moved** to an item of another space: the row waits for that item
  (`claim = 'awaiting'`) and is taken over by it, its edits merged into the
  note. A clean row is deleted instead, and the item makes it again. A
  move is followed one step only: if the awaited item moves on before it
  comes, the row gives up as a move (below). So does a row whose item went
  to a space this device still cannot write to a sync later, such as the
  owner's vault: a folder shared since the last sync is pulled after the
  vault, or by the next sync. If the awaited item is deleted for good
  instead, by its own delete, the row is deleted for good (below).
- **Deleted for good**: for a note, the edit wins over the delete, in every
  space. The note goes up again under its id (`give_up` with
  `Lost::Deleted`). A folder stays deleted unless it was restored here, see
  below.
- **Moved where this device cannot follow**: into a folder this account can
  only read or a space it does not have, on from the item it waited for, or
  `awaiting` for three syncs with no item coming. The id went with the
  item, so a note is kept as a conflict copy (below). A folder goes, and
  what is directly in it stays at the top of its own space, as for a
  folder deleted for good. In one shared with this account, its changed
  notes go to the vault instead.

While a row waits, nothing of it and nothing under it is sent.

A **clean** row, one with nothing to push, is still a real delete, with one
exception: a clean **asset** that a note on this device still shows, as a
link in its body or the live part of its Yjs state or as a file its drawing or
ink pages name (`assets::shown_in`), is kept and re-uploaded the same way
(`delete_asset` in `src-tauri/sync-core/src/sync/claim.rs`). An id merely
written in the text does not count. That note becomes its owner: other devices skip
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
not by combining. A plugin's data write, or the text it read from handwriting,
is not a change of the metadata: a note with no other unsent change takes the
name and place a pull brings (`notes.data_rev`). Any other unsent change, a
body edit included, keeps the local name and place over a rename pulled
meanwhile. A later move pulled meanwhile still places the row: it takes that
move's folder, position and trash state together, as trashing is a move. A push follows the same rules:
a revision another device put up after this device's pull is applied as a
pull applies it before anything goes up (`push::pull_unseen`). Apps before
0.5.2 merged it into their push instead and sent their own name, folder and
trash state, so a push from one of them can still undo a move or trash
made on another device in that window.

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
  space cannot be written to just then. What is in a folder that waits waits
  with it, edits to a note moved into it included: they stay on the device
  until the folder goes up.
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
- A move is followed one step: a note moved twice across spaces before a
  device with unsent changes to it syncs keeps those changes as a copy on
  that device. A move out and back into the space the row is in is no
  second step: the item there takes it over, as any item of its own space.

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
  read, and `acknowledge_push` ends the entry. A push that meets one on a
  conflict starts over and writes over it the same way.
- **A note whose payload reads and whose Yjs state does not decode** is not
  set aside. The device takes the note's metadata, keeps its own content and
  sends nothing for it. A state here that does not decode gives way to the
  pulled one, and unsent changes in it become a conflict copy (`apply_at` in
  `src-tauri/sync-core/src/sync/apply/notes.rs`). In a folder shared
  read-only the server's copy is taken as it is.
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
row that lost its item for good while it held an unsent edit goes up again
under its id, in the vault and in every shared folder, the member's too: the
edit wins over the delete, and the note comes back for everyone. The
deleter's devices have no row under the id any more, so the new item makes
it again. A device that joins later pulls the old item's delete and the new
item; the delete names no live item there, so the note stays.

A note moved where this device cannot follow is not pulled back by an
unsent edit. Under its id the row would go up as an item that the devices of
whoever moved it refuse, one id in two spaces. So the edit is kept as a
conflict copy where the note was (`claim::keep_copy`), at the top of its
space if its folder left. The copy takes the note's history and star. Copies
are made as described in
[Edits that can't merge go into a conflict copy](#edits-that-cant-merge-go-into-a-conflict-copy--by-design).
Links to the old id do not follow, and read as unknown here (see below).

Which of the two happened is read from the deleted item's metadata: a move
names where the row went (`ItemMeta::moved_to`), a delete for good does not.
When a device cannot tell (`awaiting` ran out, or the awaited item went on
or was deleted) it is treated as a move: reviving an id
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
  only read first moves the notes with unsent edits to the vault, as
  losing the folder does, and drops the rest of what is unsent there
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
  row. Only a note that came from another space brings anything from there.
  Before this, a member of a
  shared folder who knew the id of one of your vault attachments could write
  it into a shared note: the pull added the reference, and on unreleased
  0.5 `bring_attachments_along` then copied the vault blob into the share. In
  0.4 the same reference copied it when you moved that note into another
  shared folder.
- **A move takes its attachments along** (`sharing::carry_attachment`, the
  one rule every path below uses), before the notes change space. One the
  target has already stays as it is.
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
- **A revision of a note this device already moved** copies what it shows
  from the space it came from (`bring_shown_assets`), as a note that waits
  does: it starts out in both spaces, and the sweep retires the old space's
  copy once no note there claims it. An image that revision added, whose bytes arrive after it, is
  copied when they do (`apply_asset_payload`), while this device's delete of
  the note's old item is still queued. Once the move has gone up, the new
  item's word on where it came from is not enough, since whoever writes in
  the new space writes it: such bytes wait for the device that added them to
  learn of the move and put them up in the note's new space — _known
  limitation_. An attachment that names a note of another space stays out.
- **A note made from a template of another space** gets copies of what it
  shows and that space has here. So does an open note that a template's text
  is inserted into, for what both the text and the template show
  (`bring_inserted_assets`). What a sync has yet to bring there is
  written down (`awaited_assets`) and copied as it arrives
  (`bring_awaited_asset`). Only this record counts, never what a note names:
  a member of a shared folder could name a file of a space they cannot see.
  It stays on the device that wrote it down, and goes with the note, the
  template or the template's space.
- Dedup by content hash stays inside one space (`find_asset_in_scope`), and
  `pdf_page_text` is per space too.

### Unpushed work is discarded only where the user agreed — _by design_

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
- **Leaving asks, and only on this device.** The app syncs, then
  `leave_shared_collection` gives up the membership and removes the rows. If
  notes in the folder have unpushed changes, an attachment that never went up,
  or typing an editor could not save, it does nothing and returns their ids for
  the user to agree to. It checks again in the transaction that removes the
  rows and returns the ids if one is new. The membership is gone by then, so a
  user who says no gets what the next bullet says from the next sync.
- **Elsewhere they go to the trash.** When a sync finds the folder gone (left on
  another device, sharing stopped, member removed, folder deleted), copies of
  those notes go to the member's trash before the purge (`purge_local_scope`),
  as new rows: under its old id a kept note would block the shared one if the
  folder came back. A copy holds the whole note, the owner's text included: the
  member could already read it. It is trashed as of now, so the clean-up after
  the same sync leaves it alone. A notice per folder stays until it is
  dismissed (`sync.lostFolder.*` in the vault's settings). Typing that is not
  saved yet when the rows go gets no copy: what was typed during that sync, or
  what an editor or another window could not save.
- **What was only just moved in goes back.** A note or folder whose move into
  the folder was not pushed yet still has its item where it came from, and
  returns there (`take_back_moved_in`). One made on this device and moved in
  before its first sync has no such item, and counts as made in the folder.
- **A downgrade to Can view keeps the edits in Home.** The copies go to the top
  of the vault (`keep_unpushed_notes`), and the shared note comes back as the
  folder has it.
- **A deleted folder stays deleted, and takes no note with it.** A folder
  deleted for good goes on every device, whatever this one did to it or in
  it since. Only taking it out of the trash keeps it (below).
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
- **A folder restored from the trash wins over its delete.** One device
  restores the folder while another, which has not seen that, deletes it for
  good. The folder stays with what the restoring device has in it, whichever
  syncs first (`storage-core/src/restored.rs`). Nothing in the protocol says
  "restored", so each device goes by what it knows itself:
  - The one that restored remembers when the restore went out. A delete made
    before that, or arriving while the restore is unsent, does not count: the
    folder and what is in it go up again as new items under the same ids.
    The two times come from two clocks, so a device whose clock is ahead can
    have a delete taken for a later one — _known limitation_.
  - The one that deleted marks each delete it queued for something the server
    had in the trash, with the folder it was in. When it pulls that folder
    outside of the trash, it drops those deletes and reads the space from the
    start (`restored::let_go`), as a pull passes over what a delete is
    queued for.
  - The one that deleted gives up only what the server had in the trash. A
    folder it trashed itself and never sent is outside of the trash
    everywhere else, without anyone having restored it.
  - Restoring a subfolder keeps that subfolder and lets the rest go.
  - A subfolder moved out of the restored folder stays as well
    (`restored::moving`).
  - An attachment's delete says nothing of the trash. It waits until the
    space was read again, and goes only if no note there shows the
    attachment (`came_back` in `sync/apply/assets.rs`).
  - Something trashed on its own inside the folder stays deleted.
  - A device that already applied the delete has nothing to restore, and
    nothing it dropped comes back unless a device that still has it restores
    the folder.
  - A subfolder one device moves into a new folder inside the trashed one,
    before it learns of the trashing, stays with that new folder at the top
    when another device empties the trash, though nobody restored it —
    _known limitation_.
  - A note deleted for good on its own on one device, while another restores
    the folder it was in, comes back with the folder — _known limitation_.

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
- **How long trash is kept belongs to the account.** While signed in a device
  purges by the account's value, and only within an hour of a sync that read
  it, so one that is offline purges nothing. Nor does a vault that holds an
  account's data and is signed out. See
  [server-design.md](server-design.md#trash-retention).
- **The trash has two tabs.** Mine holds the vault's rows and those in
  folders this account shares; Shared holds rows in folders others share with
  it and has no Empty Trash. A row goes by its own space (`space_id` on the
  tree's summaries), as the purge does, not by the folder it is shown in. The
  same space decides whether Restore and Delete Permanently are offered, and
  the Empty Trash count comes from the backend (`trash_counts`).
- **Under a tag filter, Empty Trash deletes only the notes it shows.** Folders
  stay, even one whose notes all match: a filtered row hides what else is in
  the folder, and a sync can add to it while the question is open. The count
  is then the length of that list, not `trash_counts`. **Empty trash now** in
  the settings has no filter in view and empties everything.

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
- **A link's text gives away a title** — _accepted_. A note link is stored as
  `[Title](mindstream://note/<id>)`, so in a shared note its members read the
  title of a linked note they have no access to.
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
  it counts its document as made from the new revision. When the stored state
  held something the save lacked, the body is rendered from the merged state
  (`yrs_doc::markdown_body`). Content the renderer does not know leaves the
  stored body, which has it.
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

### A note's body can lag content this version cannot render — _known limitation_

A pull, and a save that missed one, write a Markdown note's body from the merged
Yjs state. Content a newer app added can't be rendered here, so the body keeps
one device's rendering until an editor that knows the content saves the note.
Search and previews read `body`; attachment checks also read the live Yjs state.
The rules are in [markdown-editor.md](markdown-editor.md#sync-and-body).

### Edits that can't merge go into a conflict copy — _by design_

A note's kind names the shape of its state: the editor's fragment for
Markdown ([markdown-editor.md](markdown-editor.md)), a Y.Text `body` for plugin
documents, the editor's own document for the other kinds. A pull can't merge a
Markdown row with unsent edits and no state yet with a fragment, or a plugin
document whose text each side started on its own. `apply_note_payload` then
copies the row into a new note next to it (`claim::keep_copy`, in the pull's
transaction) and the original takes the remote state and body. The original's
label becomes the remote one, so a later pull of the same version merges and
copies nothing. The original keeps its history and star.

`claim::keep_copy` makes every conflict copy, for this case and for a note
moved out of reach (above):

- **Every device makes the same copy of the same leftover.** Its id comes
  from the note's id and text (`notes::copy_id`), and its title,
  `<title> (conflict, <date of the edit>)`, from the note's title and
  `modified`, with no device name. Its first item has a uid named after its
  id (`push::first_uploads`; a copy id is a version 8 uuid,
  `notes::is_copy_id`), so two devices put up one item: the server takes the
  first, and the other device takes it in from the next pull.
- **A leftover merges into a copy that is here already**, made here or
  pulled: the later title by `modified`, the tags as a pull merges them, and
  the content when both are of the same version this app writes.
- **A copy carries no plugin data** (decided 2026-12-08), or two notes would
  hold the same Journal day. Where the copy is made next to the note, the
  note keeps the data, merged with the pulled one's. An unsent change to
  plugin data alone is lost when the note was moved out of reach, or when a
  pull brings another version of the note (below) — _known limitation_.
- **A note kept from a folder this account lost** (`keep_notes`) is
  not a conflict copy: it is the account's only copy of the note, carries
  its plugin data and gets a random id.

- **A Markdown note without a state is its body.** No editor has opened it yet
  (a new or imported note). Its body cannot be merged with another device's
  fragment, so an edit to it that differs from the pulled body is copied.
  When the pulled note has no state either, nothing is copied: the unsent body
  here stands, and the other device's edit is written over — _known limitation_.
  Whether a copy is needed is judged by the body for Markdown and by the state
  for the other kinds (`contains_state`).
- **A Markdown note with a state takes no body alone.** `notes::update`
  refuses it with `markdown_state_required`. A body-only save used to write a
  Y.Text next to the fragment, and after the next push the editor opened the
  fragment's older text over the saved body.
- **A plugin document's body is its text.** Its editor shows and saves only
  the body, so every pull writes the body from the merged Y.Text
  (`yrs_doc::text`). Two devices' edits both show, and so does what an older
  app's push merged into the state under its own body; with that body, the
  next save would delete the other side's edit from the text.
- **Plugin texts started apart are copied.** From 0.5.2 a plugin document is
  seeded alike on every device that has the same body (`yrs_doc::seed`), and
  none with a body goes up without its text, unless it is of a version this
  app does not write. Texts still start apart when two devices
  seeded different bodies of a note that reached them as a body alone, or
  when 0.5.0 or 0.5.1 seeded it with a random client. They hold two texts
  with no client in common (`plugin_texts_apart`, `yrs_doc::share_history`).
  Merged, its text would show twice, so they never merge: the note takes the
  pulled text, and a copy keeps this device's when the texts differ, also
  when it had been sent and the other device's push wrote over it. Texts
  that say the same make no copy. A 0.5.0 or 0.5.1 app merged such texts in
  its pull when the bodies matched and in its push retry, and kept its own
  body over the doubled state. A state that reaches this app so shows its
  text twice, and nothing in it is lost.
- **A pull that brings nothing new copies nothing.** When the local state holds
  every update of the pulled one (`holds_remote`), as when a device's own
  earlier push comes back after a later save, the row keeps its state.
- **Read-only shares make no copy.** The server copy is the only one kept.
- **The copy is an ordinary note**, so a copy of a demo note can be shared.
  Its title suffix is English whatever the app's language: every device
  gives the copy the same title, whatever language it runs in.
- **A space of a newer format never reaches this app.** Items carry no
  format of their own. Each space has one on the server, an app older than a
  space stops syncing that space, and the server refuses its writes there
  ([server-design.md](server-design.md#formats)). Within a format, a note can
  come in a newer version (`payload_schema`), which the next point covers.
- **Two versions of a note merge only where `note_schema::merges` says so**,
  which it does for boards up to version 3. The merged board has the higher
  version, and goes up if the server has the lower one. Otherwise a pull that
  brings a note of another version than the row's (`payload_schema`) takes it
  whole, and unsent content goes into a copy of the row's own version. Rows keep no
  synced base, so an unsent rename alone also makes a copy then (accepted).
  An unsent change to plugin data alone is lost then: plugin data belongs to
  the version and does not merge across versions, and copies carry none.

### A note of a version this app does not know is read-only — _by design_

`storage-core/src/note_schema.rs` lists the versions of each note kind this
app writes. A connection-scoped trigger, installed by `migrations::run` and on
the import's own connection, refuses any write that names the body, state or
plugin data of a note of another version, and any change of a note's version.
The pull and the reset of a read-only share go through
`note_schema::write_pulled`, the one way past it. A pulled note of an unknown
version keeps its content as it came: it is never merged or rendered here.

The app opens such a note, whatever its kind, in the Markdown editor's
read-only mode with an update notice, showing the body the newer app wrote,
and gives it no live room. Name, place, tags and trash stay writable. When a
sync converts a note open in the Markdown or Kanban editor, the editor
leaves the document and the room first, and a save the storage then refuses is
kept as a note of its own. The other kinds' editors do not do that yet: no app
writes a newer version of those kinds, and a release that versions one needs
the same guard in that editor.

### A board converts with its first edit — _by design_

Up to version 2 a card's description, labels and people were one value each,
so of two devices that changed one, one lost. Version 3 adds keys to the card
that merge, and leaves the old ones as they were
(`src/lib/kanban/kanban-yjs.ts`). Opening a board writes nothing. Its first
edit stores version 3, and `notes::update` puts the content from before into
the history first. 0.5.2 then shows the board read-only, and keeps an edit it
had not sent as a conflict copy.

A 0.5.2 device can still send an edit it made before it saw version 3. That
edit merges, under these rules:

- **Its description replaces the shared one**, whichever came first. The key
  of the shared text has a hash of the plain description in it, so a new plain
  one no longer points there. Put back to exactly what it was, the shared text
  shows again.
- **A label or person set here stands** over what 0.5.2 did with the same one.
- **A change both devices made is there twice** in a description, as in any
  shared text. Two devices that each restore the same version, or type the
  same word in the same place before they sync, show it doubled.
- **The `body` is one side's until the board's next save**, as after any merge
  of a kind Rust cannot render. Search reads `body`.

Two devices that first edit the same description apart have to make the same
shared text, or it would show twice. They write it under a client id made from
the card and the text, and the default lists of a new board under one made from
those lists. A change to what goes into either is a new version: the test
`writes these bytes` holds them.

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

A vault written before the schema baseline (0.4 and older) is moved aside as
`mindstream-obsolete-<time>-<uuid>.db`, and a fresh database starts in its
place. Nothing reads the old file again. 0.5.0 and 0.5.1 imported it; 0.5.2
removed that import, along with its tables (dropped by migration 4) and its
sync rules. A 0.4 user has to pass through 0.5.1 to keep their notes, or export
them in 0.4 and [import](../import.md) them. A 0.5.x device whose import never
reached the server uploads the imported rows as new items once it runs 0.5.2.

A vault written by a newer version is refused with a message to update the
app. On the desktop the vault picker marks the vault that failed to open and
says why in its entry. Any error the vault's window process returns from setup
reaches the coordinator before the process exits, with a fixed word for the
cases the picker translates: a newer or damaged database, the vault held by
another process, a missing vault folder, or data the window could not load.
The coordinator adds its own: the process could not start, ended before it was
ready, or took longer than 90 seconds. Anything else shows as an unexpected
error with its English log message. A direct launch (`MINDSTREAM_PROFILE_DIR`,
dev and e2e builds) still only prints the message to stderr.

### Single SQLite connection behind one mutex — _known limitation_

The whole app shares one `Mutex<Connection>` (`src-tauri/host/src/db.rs`). History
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
