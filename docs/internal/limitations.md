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

When a pull delivers a tombstone for a row that has unpushed local edits
(`dirty = 1`), the sync does **not** delete it. Instead it _detaches_ the row —
drops its link to the copy on the server but keeps the row and
its edits — and lets the next push re-home it (`apply_remote_delete` in
`src-tauri/src/sync/claim.rs`). Two consequences, both intentional:

- **Re-home is non-destructive.** Sharing a folder tombstones its items out of
  the vault and recreates them in a scope collection. A device holding an offline
  edit detaches its vault copy on the tombstone, then the scope pull reclaims the
  same row by stable `id` and CRDT-merges the edit in. The sync runs in
  pull → scope → push phases so the reclaim happens before the vault push, which
  otherwise would resurrect the detached row as an orphan.
- **Edit wins over delete.** A genuine "B deletes note N while A edited it
  offline" conflict resolves by **resurrecting** A's edited copy, not by honouring
  the delete. This is the safe default (never silently lose unpushed work), but it
  means a delete is not guaranteed to stick if another device was concurrently
  editing offline. There is no way to distinguish "I meant to delete" from a
  re-home at the receiving end.

- **A move takes in what it has not seen.** Moving a note between the vault and
  a shared folder deletes its old item, and the device may not have pulled the
  item's latest revision. Each queued delete records the revision the device
  last merged (`tombstones.seen_etag`). When the server has another one, the
  delete step fetches it and merges it into the moved row first
  (`absorb_unseen_note`), so the row goes up in its new place with both sides'
  edits. A real delete has no row to merge into and still wins over an edit the
  deleting device never saw: bringing the note back would not bring back its
  images, whose deletes are queued with it.
- **A retired item does not reclaim its row.** A pulled revision of a note
  item queued for deletion here is merged into the note it was, if that still
  exists, and nothing more (`absorb_retired_note`). An attachment's is
  skipped. If the row went back under that item, as it could
  for a note moved out of a space and back in before a sync, the queued delete
  would remove the item under it and the next push would be lost.
- **The later of two moves wins.** A move inside one space changes a field
  of the row's item, and the later write wins there as it always did. A move
  between spaces makes a new item, so two devices of one account that move
  the same note or folder to different spaces while apart leave an item in
  each, and each device refuses the other's (`may_claim`). Which move counts
  is decided by the account's own record of it: every move between spaces a
  device makes is written to `placements` and synced as an `ms-md-placement`
  item of the vault, which nobody else can write. Records for one row are
  ordered by the time of the row's own last move, then by the carries
  since (which knew of which, how near the folder was, and when), then a
  nonce. A move is stamped no earlier than a
  millisecond after the record the device knew when it made it, so a move
  made knowing of another wins whatever the clocks say and device time
  decides only between moves made while apart. An item of the space the latest
  record names takes the row from the space the move that lost put it in
  (`follow_record`): content is merged, the item in the other space is
  queued for deletion, and a folder takes what is in it along. Nothing is
  copied.
  - A record says where the account put a row, not where it is now: the
    owner of a folder it was put in can move it on. So the row is taken only
    from where it was, on this device, when the record that lost met the one
    that won (`placements.taken_from`, kept on the device and cleared once
    the row has arrived). From anywhere else the space it is in has to let
    it go first, as for any move. Taken from wherever it is, a note that
    left a folder on someone else's word could be drawn back into it by an
    item forged there.
  - An item never moves a row on its own word. Whoever can write to a shared
    folder can put an item there under any id, and a placement item found in
    a shared folder is ignored.
  - A folder's move carries every row in it, and each gets a record of
    that (`placements::moved_along`, `carried_at`). A move of the row itself
    wins over a carry, whichever came later: a note one device moved out of
    a folder stays where it was put when another device moves that folder
    without knowing. A folder moved by a device that knew of the note's
    move takes it along again. A carry made knowing of another wins over it
    (`gen`: one more than the device had seen the server hold). Of two made
    without knowing of each other the one by the nearer folder wins
    (`depth`), then the later: with a folder moved on one device and the
    folder it is in on another, what is in the inner folder goes where the
    inner folder went. The records
    also keep any of them from naming a space the account has since taken
    the row out of. Sharing a folder carries what is in it, so a large
    folder writes as many records as it has rows.
  - The record goes up before anything else in a push. A device that pulls
    the item first refuses it and holds that space's cursor (`settle_held`),
    and the next sync brings the record. A record that comes after the
    cursor has moved past the item has that space pulled whole again
    (`replay_space`), once the sync's pulls are over.
  - What is in a followed folder goes with it (`let_go_of_contents`), and
    the records say how. A row whose own record names the new space was
    carried there by the device that moved the folder, which sends an item
    for it: the row is let go and waits for that item (`released` from 3
    up, which no push sends and only an item of that space may claim), and
    is claimed like any row that moves. A row with no such record that
    device never saw, such as a note made in the folder on the device whose
    move lost: this device takes it along itself and writes that down. A
    row whose own record names a third space stays, for the item of that
    space to take.
  - A row that has waited three syncs has no item coming, because the other
    device deleted it since. It then goes where its folder is and is sent
    from here (`carry_waited_out_rows`).
  - A row is never followed into a folder this account can only read. That
    folder takes what the server has, and the item in the space the row is
    in would be deleted with whatever only it holds. For a member with two
    devices that moved one note to two folders, one of them read-only since,
    the note stays in both — _known limitation_.
  - Two devices that move one row into the same space while apart each
    upload an item for it, and a later move out deletes only the one the
    moving device holds — _known limitation_.
  - Records are never deleted, so a vault keeps one small item for every
    note or folder that was ever moved, trashed or deleted after it had
    synced.
  - A member of both folders has no record to go by. It keeps the row where
    it first saw it and gives up on the other folder's item. The notes and
    folders it gave up on are kept (`note_passed_over`), and when the first
    folder lets one go, the second is pulled again from the start
    (`come_back_for`).
  - A device that does not hold the row in the losing space does not delete
    the item there. That is left to one that does, which is at least the
    device that moved it. Until that device syncs, members of the losing
    folder still see the note, and a device that has it nowhere yet shows it
    in whichever space it pulled first.
  - A member who renamed such a folder offline sends it back to the first
    folder under its id before the second is pulled again, and it stays
    split for that member — _known limitation_. A note waits a sync
    (below); a folder does not, since the notes in it would arrive at other
    devices without it.
  - A device that pushed a move, signed out before learning that it lost
    and signs back in no longer knows the item it left in the losing space,
    and does not delete it — _known limitation_. Another device that holds
    the row there does. If none does, members of that folder keep seeing
    the note.
  - The records on a device belong to the account that wrote them, by
    server and user (`sync_state` row `placements-owner`). They survive a sign-out, so that
    a move that lost can still give way after signing back in, and are
    dropped when another account signs in.
  - A row is in the space its folder is in. A note filed or restored into a
    folder on one device, while another moved or shared that folder without
    knowing, has a record of its own that beats the folder's carry, or was
    never seen in the folder by the device that moved it. Once every space
    has been pulled it follows its folder (`follow_parent_space`), as a
    carry that the record of filing it does not beat.
  - A delete counts as a move. A note trashed on one device stays in the
    trash when another moved the folder it was in without having seen
    that: the trash is written down like any move of the note itself. It
    stays in its space and goes to the top of it (`follow_parent_space`),
    where a restore would put it. A
    note or folder deleted for good is written down too, as a record with
    `deleted` set (`placements::deleted`), which wins over the carry the
    same way. The copy the carry made is deleted, by any device of the
    account that holds it in a space a move the delete did not know of
    took it to (`placements.strays`, `drop_rows_deleted_elsewhere`). The
    space the row was in before, as the deleting device knew, is not one:
    a row left there outlived the delete by an edit. That includes the device that deleted
    it, where the item of the other space makes the row again for the
    length of one pull.
    - A note changed after the delete, going by the two devices' clocks,
      stays where the folder took it: an edit wins over a delete. One
      changed before it, on the device that carried it and not yet sent,
      is deleted with what was changed — _known limitation_, and the one
      place a delete wins over an edit. A folder stays while something is
      in it.
    - Only this account's devices go by the record. A member who moved the
      folder without having seen the delete brings the note back —
      _known limitation_.
    - A row that never had an item and was never moved gets no record:
      no other device has it.
    - A note trashed first and deleted later takes along what its trash
      record had beaten (`lost`), so the copy of a carry that lost to the
      trash is dropped by the delete too. The deleting device pulls the
      space again if it had given up on that copy's item.
    - A device that learns of the delete only while it pushes has sent the
      copy by then, and deletes it with its next sync. Someone who edits
      the copy in between brings the note back.
    - A carry that ends in the space the row was deleted in still brings
      it back — _known limitation_. A record never counts its own space
      as lost: there, a row that outlived the delete did so by an edit.
    - The device that deleted the note deletes the copy the carry made
      with it. A member's edit to that copy that lands between that
      device's pull and its push is deleted too — _known limitation_, as
      for any delete that races an edit by seconds.
  - A move inside one space is written down too (`placements::moved_within`),
    though it changes no space: it is the user putting the row somewhere on
    purpose. A note filed in another vault folder on one device stays there
    when another device moves the folder it used to be in into a shared
    folder and carries it off. The device that carried it keeps the item it
    was about to delete (`keep_item_the_record_names`), and a row that was
    let go is not claimed by a space whose record lost (`placements.lost`,
    `may_claim`). Trashing or restoring a row is written down the same way
    (`placements::put`), in the space the row is in.
  - A move made by an app from before the records has none, and two such
    moves of one row stay split — _known limitation_.
  - A first sync that pulls a shared folder before the space a note is
    really in takes an item forged under that note's id for the note, and
    refuses the real one — _known limitation_, and older than the records.
    Only a member of a folder this account takes part in can do it, and it
    draws nothing out of the note.
- **An edit to a note someone else took out of a shared folder becomes a
  new note there.** The row outlives the delete (above), and under its old
  id it would go up as an item that the devices of whoever moved the note
  refuse for good, visible to some members and not to others. So a note of
  a shared folder that was let go and that no space claimed gets a new id,
  and its attachments with it (`recover_unclaimed_notes`). Links to the old
  id do not follow. In the vault the note still comes back under its id.
  - A note the owner moved into a folder this account can only read is kept
    the same way: that folder's item would replace what the row holds, so
    it is refused until the edit has its new id (`claim_note`). So is a
    note made or edited here in a folder that the owner moved into such a
    folder. With its folder gone from the space it is in, the new note goes
    to the top of the shared folder.
  - A folder the owner took out is let go with the changed notes in it
    (`keep_unpushed_notes_under`). When it went to another shared folder
    the member can write, its item there claims it and the changes merge
    into the notes, as for a note moved on its own. When no space claims
    it, it was deleted or went where the member cannot see, and the changed
    notes go to the top of the member's own vault (`keep_unpushed_notes`).
    It waits one sync for that too (`released = 2` on the folder), and
    no note or folder in it is sent meanwhile. A folder the member moves
    while it waits still goes, and the move with it — _known limitation_.
    An image added meanwhile to a note in it and to one outside it shows
    broken in the outside note for others — _known limitation_. When the folder arrives in the other
    space within that sync and a changed note in it only later, the note
    has waited out and becomes a new note at the top of the folder it was
    shared in — _known limitation_, as for a note moved on its own.
  - **TODO**: an editor that has the note open closes when the note gets
    its new id, with no word of why, and the note has to be opened again
    from the tree. Nothing typed is lost that was saved. The sync should
    tell the frontend which id became which (`SyncCompletedEvent`), and the
    tab should carry on with the new note.
  - It waits one sync first (`released = 2`, which the push skips). A move
    deletes the old item before it makes the new one, and a device that
    syncs in between sees only the delete. If the move takes longer than
    that, the edit ends up in a new note next to the moved one.
  - A note that the item of another space can take from here, going by
    the account's record, keeps its id and goes up where it is.
- **Placement follows the space.** A note or folder that another space takes
  over gets its parent from the incoming item, even with unpushed changes. Its
  old parent belongs to the space it left. A name changed here is still kept.

A **clean** (non-dirty) row is still a real delete, with one exception: a clean
**asset** that a note on this device still shows, from its body or the live part
of its Yjs state, is kept and re-uploaded the same way (`note_still_drawing` in
`src-tauri/src/sync/claim.rs`). That note becomes its owner: other devices skip
an asset whose owner they do not have, and the note that created it may be
deleted later. The device that sent the delete judged from its
own copy of the note, which can lag. History doesn't count as a reference here:
it is per-device, and counting it would bring back images that were removed on
purpose. A device on an older version that keeps deleting such an asset gets it
re-uploaded after each of its deletes until it updates. **Signatures** are
excluded — they hard-delete on a tombstone regardless of dirty state.

Known asymmetry: note bodies are CRDT-merged, but note/folder _metadata_
(title, parent, trash, rename) is last-write-wins — preserved when dirty, but
not merged. A concurrent offline rename on two devices resolves last-writer-wins,
not by combining.

### Losing a shared folder keeps unpushed work — _by design_

- **Stop sharing syncs first.** `stop_sharing_collection` runs a sync and then
  pulls the folder once more (`pull_shared_folder`), and fails when either
  does: a sync alone does not fail for one folder it could not pull. Deleting
  the collection deletes whatever was not pulled. A second sync right after
  pushes the vault copies. A member's push that lands between that last pull
  and the delete is still lost. So is a format raise there: the server refuses
  the delete, but the share's local metadata is already gone, the command
  reports success and the folder stays shared with no Stop Sharing left to
  retry.
- **The owner's other devices follow.** A device that finds a collection it
  shares gone releases the rows to the vault (`release_owned_scope`), where the
  copies of the device that stopped sharing claim them by id and its own
  unpushed edits merge in.
- **A member keeps what never synced.** When a folder is taken away (sharing
  stopped, member removed, folder deleted), notes with `dirty = 1` move to the
  top of the member's vault before the purge (`keep_unpushed_notes`), as new
  rows: under its old id a kept note would block the shared one if the folder
  came back. A kept note holds the whole note, the owner's text included: the
  member could already read it. Leaving a folder keeps nothing, and neither does a
  downgrade to Can view, which still discards the member's unpushed edits.
- **A deleted folder does not take unpushed notes with it.** Deleting a
  folder's row deletes the rows in it, so a pulled folder delete first moves
  the notes with `dirty = 1` in its subtree out (`keep_unpushed_notes_under`).
  In a folder shared with this account they are kept as above. Anywhere else
  the folder itself is let go. If the delete was half of a move, the folder's
  copy in the other space claims the row, and what was made in it and never
  went up follows it there (`apply_folder_payload`). If no space has claimed
  it by the end of the pull, it was a delete, and the folder goes up again
  with those notes in it (`reupload_unclaimed_folders`).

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
- **One trash view shows everything** — _known limitation_. Owned and
  shared-with-me items are mixed. TODO: separate trash views for the two.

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
dirty Markdown row that has no state yet with a fragment, or a plugin document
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

### A push can miss an edit made in the same millisecond — _known limitation_

After a push, `acknowledge_push` (`src-tauri/src/sync/push.rs`) clears a row's
`dirty` flag only if its `modified` time still equals the one it uploaded.
Times are whole milliseconds, so an edit that lands in the same millisecond as
the uploaded one, after the push read the row, looks unchanged and stays
unsent until the row changes again. Nothing is lost on the device. The planned
`rev` / `pushed_rev` pair replaces the comparison.

## Persistence & backend

### A vault from another version of the app — _known limitation_

A vault written before the schema baseline is moved aside as
`mindstream-obsolete-<time>-<uuid>.db` and the app starts an empty one. The app
only logs this. It shows no notice, and the old notes come back only through
the version that wrote them, by export and import.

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
