# Known limitations

Some behaviour that looks like a bug is a deliberate trade-off, and some is not
built yet. Check here before you report a problem with history, sync or an
import.

## History and restoring

### Restoring while others edit keeps their unseen changes

_Known limitation._ Restoring an earlier version replaces the note for
everyone editing it live, but it only removes what your device had already
seen. A change someone made at the same moment, or offline and synced later,
survives the restore, and you get the restored version plus their change. Every
device ends up with the same note, but you may have stray content to tidy up.

When other people are editing a Markdown note or a PDF, the app asks before it
restores. For Kanban boards, handwritten notes and drawing canvases it doesn't
ask yet, so check with the others first. Asking there too is planned. Typst
documents are not edited live, so none of this applies to them.

### History stays on the device that made it

_By design._ Each device keeps its own history of a note, and history never
syncs. A restored version reaches your other devices as an ordinary change.
The version list, the restore entry and its **Undo** button stay on the device
you restored on, so there is no shared record of who restored what, or when.

### A version with your edits and synced ones counts as yours

_By design._ Each version in **History** says **This device** or **From
sync**. A version holds every change since the one before it. If you edit a
note while changes from another device or a collaborator arrive, the version
holds both and says **This device**. **From sync** means none of its changes
were made here. In a drawing canvas, other people's live edits count as
**This device** too.

### Ctrl+Z doesn't undo a restore

_By design._ Ctrl+Z undoes your own edits, such as typing, a pen stroke or an
annotation. It never undoes a restore, in any kind of note. Use the **Undo**
button that appears after the restore. It shows only on the device that
restored, and it is gone once you restart the app. After that, restore the
version from just before the restore, which stays in **History**. **Undo** puts
the note back as it was before the restore. Changes that came after the restore
go too, and the app keeps a version with them first.

## Sync and sharing

### A deleted note comes back if another device edited it offline

_By design._ If you delete a note while another device has changes to it that
have not synced yet, the note comes back when that device syncs, under the
same name and with links to it working, for everyone in its folder. The app
never throws away edits that have not reached the server. Delete the note
again once both devices are in sync.

A deleted folder doesn't come back. Notes in it with changes that had not
synced yet are kept at the top of your notes, or of the shared folder they
were in, and the folder and everything else in it stays deleted. That holds
even when the other device moved the folder somewhere else meanwhile. A
subfolder or note added on another device after yours last synced is kept at
the top too.

A folder someone took out of the trash does come back. If one device restores
it while another deletes it for good, by hand or because the trash was old
enough, the folder stays with everything the restoring device has in it. If
that device had already synced the delete, there is nothing left to restore.

If someone moved the note to a place your device can't follow, such as their
own notes or a folder you can only view, it stays where they put it. Your edit
is kept as a copy where the note used to be, named `<title> (conflict, <date>)`.
A note you have open moves to the copy with a short notice. If the note, or
its folder, moved to another shared folder you can edit, your edit goes into
the moved note instead. If it moved more than once across shared folders
before your device synced, your edit is kept as a copy.

### Renames and moves don't merge

_By design._ A note's content merges, so if two people edit it offline, both
keep their changes. Its title, its folder and whether it is in the trash don't
merge.

- If two devices rename the same note offline, the rename that syncs last
  wins.
- A device that syncs unsynced edits to a note also sends the title it has. If
  someone renamed the note meanwhile, that puts the old title back.
- Putting a note in the trash counts as a move. If two devices move the same
  note or folder, the move made last wins, whichever device syncs first, and
  it keeps the edits from both.
- An edit on another device doesn't take a note out of the trash. The note
  stays there with the edit.
- A note you moved, put in the trash or deleted stays that way when another
  device that hadn't seen this moves the folder it used to be in. Only an edit
  made to it after you deleted it brings it back, in the moved folder.

### Some edits are kept in a conflict copy

_By design._ Most edits merge, including those to a Typst document or another
plugin's document. Two cases don't:

- A plugin's document that reached two devices before anyone had edited it,
  when a device on 0.5.1 or earlier changed it and the other changed it too
  before either synced.
- A note that a newer version of the app changed to a shape your version
  can't edit, while your device had changes to it that hadn't synced. A
  rename alone counts too.

The note keeps the version on the server, and a device whose version differs
puts its own in a new note next to it, named `<title> (conflict, <date>)`.
Two devices that hold the same changes make one such note. Compare the two
and delete the one you don't need. The new note doesn't get the star, and
data a plugin keeps on the note, such as the Journal's day, stays with the
note only.

Data a plugin wrote to a note on your device is lost if it hadn't synced when
someone moved the note to a place your device can't follow, or when a newer
version of the app changed the note.

### Your changes to a shared folder wait for its owner to update

_By design._ When you use a newer version of the app than the owner of a
folder shared with you, you see the folder's changes, but your own changes to
it stay on your device until the owner updates. A notification says so. When
you use an older version than the owner, your app stops syncing that folder
until you update; your other notes keep syncing.

### An item sync can't read is set aside

_By design._ When the server holds an item this app can't read, sync skips it,
marks it in the file tree and says so in a notification. See
[Items sync can't read](sync-and-sharing.md#items-sync-cant-read).

- An item your device never had has nothing to mark. In a shared folder the
  mark sits on the shared folder. In your own notes only the notification
  lists it.
- The app reads the item again only when it changes on the server. An item
  that a newer version of the app can read stays set aside until it changes,
  or until you sign in again on that device.
- If no version on the server can be read, nothing can be recovered from
  there. Your device keeps what it had.
- After you restore a backup, the app finds such items again at its next
  sync.

### An attachment shows only in its own folder

_By design._ A note moved into or out of a shared folder takes its images and
files with it. If another note still shows one of them, each place keeps its
own copy, so the image is stored once in your notes and once in the shared
folder, and both count toward storage on the server. A link to an attachment
copied by hand from a note in another shared folder, or between your notes and
a shared folder, shows nothing. Nothing of yours reaches a shared folder
unless you move it there.

### Each device has its own welcome notes

_By design._ Setup can add a few welcome notes. They are ordinary notes, so two
devices that each added them hold two copies after they sync. Delete the ones
you don't need.

## Links

### A link to a note you can't see looks like one to a missing note

_By design._ A link to a note that is in the trash, deleted, or not available
to you gets an icon in front of it, and its tooltip says which. Mindstream
can't tell a note kept in a folder you don't share from a note deleted there,
so both read "This note isn't available to you." A note in the trash opens
read-only. The text of a link is part of the note it stands in, so a link in a
shared note shows everyone in that folder the title it was made with, even when
the linked note is private.

### Title links pick the most recently edited note

_By design._ A `[[Title]]` link typed into a note is followed by title,
ignoring case and notes in the trash. If several notes share that title, it
opens the one edited most recently, so the target can change as you rename
or edit notes.

### Links into other apps open only for some apps

_By design._ In the desktop and Android apps, a click on a link opens web pages,
mail addresses and phone numbers, and items in Zotero, DEVONthink, Obsidian,
Logseq, Joplin, Bear, Evernote, Things and Todoist. The other app has to be
installed. Any other link, such as `file:` or `vscode:`, stays in the note but
a click on it does nothing, because anyone who can edit a shared note chooses
its links and some apps run commands from one. In the web app the browser
decides, and usually asks before it starts another app.

## Drawing canvases

### X, Reddit and GitHub Gist embeds don't show

_Known limitation._ Posts from X (Twitter), Reddit and GitHub Gist embed
through a script from their site, and the app only runs its own scripts. A
drawing shows the address of such an embed with an **Open in browser** button
instead of the post.

### YouTube videos don't play inside drawings on Linux and macOS

_Known limitation._ On Linux and macOS, YouTube won't play videos embedded in
the app. A YouTube embed there shows the video's thumbnail and a **Watch on
YouTube** button that opens it in the browser.

## PDFs

### A print-ready PDF can't show every character in a comment

_By design._ The comments page of a **Print-ready PDF** export uses a font
that covers Western European languages only. Most accented letters it lacks
become the plain letter, so ő prints as o. Other characters it lacks, such as
Chinese, Cyrillic, ł or an emoji, print as question marks. The app tells you
after the export when that happened. An **Annotated PDF** export keeps the
comments as they are.

## Attachments

### A PDF or picture can't be larger than 999 MB

_Known limitation._ The database keeps each file in one row, and a row holds
less than 1 GB. The web app says so when a file is larger. Below that it needs
free memory of about three times the file's size while it stores the file, so a
phone can run out much earlier. The import then fails and leaves no note
behind.

## Import

### Evernote links between notes are matched by title

_Known limitation._ Most Evernote exports leave out the IDs that links between
notes refer to, so the importer matches each link by its text, which Evernote
sets to the title of the note it points to. If two notes share a title, a link
can reach the wrong one. Exports that include the IDs link exactly. A link
that matches nothing keeps its text and loses the link.

### Obsidian note embeds become plain links

_By design._ `![[Some note]]` shows one note inside another in Obsidian.
Mindstream has no equivalent, so the embed becomes an ordinary link to the
same note. Image and file embeds such as `![[diagram.png]]` are imported as
attachments.

### Canvases and Excalidraw drawings don't become drawing canvases

_Planned._ The importer skips Obsidian `.canvas` files. Drawings from the
Excalidraw plugin arrive as Markdown notes holding the plugin's data, not as
drawing canvases. Importing both as drawing canvases is not built yet.

### Some duplicate attachments are not merged

_By design._ Identical attachments in your notes, or in one shared folder, are
stored once, whether they come from an import or are added by hand. Two
devices that attach the same file while offline each keep their copy after
they sync.
