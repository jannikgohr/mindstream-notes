# Known limitations

Some behaviour that looks like a bug is a deliberate trade-off, and some is not
built yet. Check here before you report a problem with history, sync or an
import. Each entry says whether it is **by design**, a **known limitation**,
**planned** or **deprecated**.

## History and restoring

### Restoring while others edit keeps their unseen changes — _known limitation_

Restoring an earlier version replaces the note for everyone editing it live.
It only removes what your device had already seen, though. A change someone
made at the same moment, or made offline and synced later, survives the
restore: you get the restored version plus their change. The note never ends up
different on two devices, but you may have stray content to tidy up.

When other people are editing a Markdown note or a PDF, the app asks before it
restores. For Kanban boards, handwritten notes and drawing canvases it does not
ask yet, so check with the others first. Typst documents are not edited live,
so none of this applies to them.

### History stays on the device that made it — _by design_

Each device keeps its own history of a note, and history is never synced. When
you restore a version, the restored content syncs to your other devices, but
the version list, the restore entry and its **Undo** button stay on the device
you restored on. Another device only sees that the note changed, so there is no
shared record of who restored what, or when.

### A version with your edits and synced ones counts as yours — _by design_

Each version in History says **This device** or **From sync**. A version holds
every change since the one before it, so when you edit a note while changes
from another device or a collaborator arrive, the version holds both and says
**This device**. **From sync** means none of its changes were made here.

### Undo after a restore is temporary — _by design_

After a restore, **Undo** takes the note back to how it was. The button only
appears on the device that restored, and it is gone once you restart the app.
The version from just before the restore stays in History, so you can still go
back by restoring that.

### Ctrl+Z does not undo a restore — _by design_

Ctrl+Z undoes your own edits: typing, a pen stroke, an annotation. It never
undoes a restore, in any kind of note. Use **Undo** after the restore, or
restore the earlier version from History.

## Sync and sharing

### A deleted note comes back if another device edited it offline — _by design_

If you delete a note while another device has changes to it that have not
synced yet, the note comes back when that device syncs. The app never throws
away edits that have not reached the server, so the edit wins over the delete.
Delete the note again once both devices are in sync.

This holds in shared folders too: the note comes back under the same name and
links, for everyone in the folder.

If someone moved the note out of the folder instead, to a place your device
can't follow, the moved note stays where it was put and your edit is kept as a
copy where it used to be, named `<title> (conflict, <date>)`. A note you have
open moves to the copy with a short notice. If the note, or the folder it is
in, was moved to another shared folder you can edit, your edit goes into the
moved note instead.

### Renames and moves don't merge — _by design_

The content of a note merges: if two people edit the same note offline, both
keep their changes. A note's title, its folder and whether it is in the trash
don't merge. If two devices rename the same note while offline, the rename
that syncs last wins. Putting a note in the trash counts as a move, and if two
devices move it, the move made last wins. An edit on another device doesn't
take a note out of the trash; the note stays there with the edit.

A move into, out of or between shared folders is decided by when it was made,
not when it synced: if two of your devices move the same note or folder to
different places while offline, it ends up where the later move put it, with
the edits from both. A note you moved yourself stays where you put it even if
another device moves the folder it used to be in afterwards. The same goes for
a note you put in the trash or deleted: it stays there or stays deleted. Only
an edit made to it after you deleted it brings it back, in the moved folder.

### Some edits are kept in a conflict copy — _by design_

Most edits merge. One kind can't: two devices changed the same document from a
plugin, such as a Typst document, before either synced.

The note then takes the other device's version. This device's edits go into a
new note next to it, with "(conflict, …)", this device's name and the date
after its title. Compare the two and delete the one you don't need.

### An item sync cannot read is set aside — _by design_

When the server holds an item this app cannot read, sync skips it, marks it in
the file tree and says so in a notification, see
[How sync works](sync-and-sharing.md#how-sync-works). Some of what follows
from that:

- An item your device never had has no row of its own. In a shared folder the
  mark sits on the shared folder. In your own notes only the notification
  lists it.
- The app reads such an item again only when it changes on the server. One
  that a newer version of the app could read stays set aside until it
  changes, or until the device signs in again and syncs everything from the
  start.
- If no version on the server can be read, nothing can be recovered from
  there. Your device keeps what it had.
- A backup leaves the list behind. After a restore, the app syncs the folders
  that had such items from the start and finds them again.

### An attachment shows only in its own folder — _by design_

A note moved into or out of a shared folder takes its images and files with
it. When another note still shows one of them, each place keeps its own copy,
so a shared image is stored once in your vault and once in the shared folder.
A link to an attachment copied by hand from a note in another shared folder,
or from your vault into a shared folder, shows nothing: nothing of yours
reaches a shared folder unless you move it there.

### Each device has its own welcome notes — _by design_

Setup can add a few welcome notes. They are ordinary notes, so you can edit,
move and share them like any other. Two devices that each added them hold two
copies after they sync. Delete the ones you don't need.

## Drawing canvases

### X, Reddit and GitHub Gist embeds don't show — _known limitation_

Posts from X (Twitter), Reddit and GitHub Gist embed through a script from
their site, and the app only runs its own scripts. A drawing shows the address
of such an embed with an **Open in browser** button instead of the post.

### YouTube videos don't play inside drawings on Linux and macOS — _known limitation_

YouTube only plays an embedded video for a page that tells it where the video
is shown, through the browser's `Referer` header. On Linux and macOS the app's
pages come from a `tauri://` address, which sends no `Referer`, and the player
would only show "Error 153". So there a YouTube embed shows the video's
thumbnail and a **Watch on YouTube** button that opens it in the browser.

## Import

The importer and what each format maps to are described in
[Importing notes](import.md).

### Evernote links between notes are matched by title — _known limitation_

Most Evernote exports leave out the IDs that links between notes refer to, so
the importer matches each link by its text, which Evernote sets to the title of
the note it points to. If two notes share a title, a link can reach the wrong
one. Exports that do include the IDs link exactly. A link that matches nothing
keeps its text and loses the link.

### Obsidian note embeds become plain links — _by design_

`![[Some note]]` shows one note inside another in Obsidian. Mindstream has no
equivalent, so the embed becomes an ordinary link to the same note. Image and
file embeds such as `![[diagram.png]]` are imported as attachments.

### Canvas and Excalidraw files are not imported as drawing canvases — _planned_

Obsidian `.canvas` files and the Excalidraw plugin's drawings are skipped. They
could become drawing canvases, but that import has not been written.

### Some duplicate attachments are not merged — _by design_

Identical attachments are stored once, whether they come from an import or are
added by hand. Two devices that attach the same file while offline each keep
their copy after they sync, because merging them would mean rewriting the notes
that point at them.

### A link to a note you can't see looks like one to a missing note

A link to a note that is in the trash, deleted, or not available to you gets
an icon in front of it. Mindstream can't tell a note someone keeps in a folder
you don't share from a note that was deleted there, so both show a question
mark and read "This note isn't available to you."

### Title links pick the most recently edited note

A bare `[[Title]]` link typed into a note is followed by title. If several notes
share that title, it opens the one edited most recently, so the target can
change as you rename notes.
