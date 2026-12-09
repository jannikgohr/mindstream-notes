# Moving to 0.5

Mindstream 0.5 stores notes in a new format and talks to the sync server in a
new way. On its first start it brings the notes of a 0.4 vault over by itself,
so you don't need to export anything. What does not carry over is the
connection to other devices and people: 0.4 and 0.5 can't sync with each
other, and a 0.5 sync server starts empty.

The update prompt in 0.4 offers 0.5 like any other update and gives no warning,
which is why this page exists. Read it before you update if you sync or share
folders.

## Before you update

- Make a backup in 0.4 under **Settings → Data & Backup**. It is your way back
  if you change your mind, and on Android the only one.
- If you sync, let every device sync once more, so they all hold the same
  notes.
- If someone else runs your sync server, ask them when they update it. See
  [Updating a household or team](#updating-a-household-or-team).

## What happens on the first start

1. The app moves the old database of a vault aside, unchanged, and starts a
   new one in its place.
2. On the desktop, it brings the notes of every vault over before it opens a
   window, so the window can take a while to appear when a vault is large or
   has many attachments. If the app is closed in the middle, nothing is half
   done: the next start does that vault's import again.
3. On the desktop, the first window then lists each vault: how many notes,
   folders and attachments came over, the folders that were shared, and where
   the old data is kept. The list shows until you close it with **Continue**.

The import happens once per vault. Later starts open the new vaults as usual.

A vault the first start could not import, for example because another
program had it open, is imported the first time you open it. So is a vault
restored from a 0.4 backup later. A screen then says that your notes are being
brought over, and you can't leave it until the import is done. Android and
the browser always show this screen.

A failed import is tried again at the next start. The list says so.

## Where the old data is

The import never changes or deletes the old database. It stays as a backup:

- Desktop: a file named `mindstream-obsolete-<date>-<id>.db` in the vault's data
  folder, next to `mindstream.db`. **Settings → Data & Backup → Open data
  folder** shows it. Delete it once you are sure everything came over and you
  won't go back to 0.4.
- Android: the same file, in storage that only the app can reach. Uninstalling
  the app deletes it.
- Browser: a database named `obsolete-<time>-notes.sqlite3` in the site's
  storage. It goes when you clear the site's data.

## What comes over

- Notes with their title, text, kind, folder, position, favourite mark, tags,
  and when they were created and last changed
- Folders, with their names and order
- Attachments, with the same ids, so links in notes keep working
- Drawings, handwriting, PDF notes and plugin documents, as they were
- Saved signatures
- The trash: what was in the trash is still in the trash, in the folder it was
  deleted from. If that folder is gone, it is at the top of the vault.

Settings such as the theme, language and shortcuts are not part of the
database, so the update leaves them as they were.

## What does not come over

- Version history. The old database still has it, but 0.5 can't show it.
- Which plugins are turned on and approved in the vault, and their settings
  for it. Plugins you installed stay on the device. Turn them on and approve
  them again in **Settings → Plugins**.
- The custom dictionary and the choice of handwriting recognizer
- Sync state. You stay signed in, but see
  [Sync after the update](#sync-after-the-update).
- Shared folders, see below

## Shared folders

Sharing does not carry over. A folder you shared, and a folder someone shared
with you, both come over as plain folders in your vault, with everything in
them. The screen after the import lists them. Until the folder is shared again,
your copy is private: your changes don't reach the other people, and theirs
don't reach you.

To work on a folder together again, its owner shares it again once everyone has
an account on the 0.5 server. Everyone has a new account key then, so if you
compared key digits with someone before, compare them again.

If you were a member of the folder, accept the invitation. You don't need to
delete your copy first: at your next sync it becomes the shared folder, and its
notes keep their ids, so links to them keep working. Each of your devices does
this at its own next sync.

- A note that is the same in your copy and in the owner's folder is simply
  shared again.
- In a folder you can edit, a note that had been opened in the editor before
  the update, in your copy and in the owner's, takes the changes from both
  sides.
- In a folder you can edit, if your version of a note differs and the two
  can't be combined, both are kept. The note keeps one version, and the other
  becomes a copy titled `<title> (conflict, <date>)`, shared next to the note.
  For a note only ever saved as plain text, the version changed last stays in
  the note.
- In a folder you can only read, the note always shows the owner's version. If
  your copy holds text the owner's version doesn't have, even in a note opened
  in the editor, your version becomes a copy titled `<title> (conflict, <date>)`
  at the top of your vault.
- Notes in your copy that the owner's folder doesn't have, such as notes you
  added after the update, stay yours and move to the top of your vault. Move
  them into the shared folder if you want to share them.
- A note or folder you moved out of your copy stays where you put it. You
  don't see the owner's version of it in the shared folder, nor what the owner
  keeps in such a folder.

The folder takes the owner's name, so if you renamed your copy, it gets the
owner's name again. It moves to **Shared**, like any folder shared with you,
wherever your copy was in your vault.

## Sync after the update

0.5 syncs only with a 0.5 server, and a 0.5 server starts with no accounts and
no notes. Your notes reach the new server from your devices, after the import.

While the server still runs 0.4, a 0.5 app stays signed in but stops syncing.
A notification says the server uses an older protocol and has to be updated.
Nothing is sent to the old server, and your changes wait on the device.

Once the server runs 0.5, your old account is gone from it. At its next sync
the app finds its session refused, signs out and says so in a notification.
Your notes stay on the device. Signing in fails until the account exists on
the new server, so create the account again. The same username and password
work if nobody took the name first. If the server only lets people in with a
signup code, ask its administrator for one. You get a new recovery key.
Keep it. The old one belonged to the old server.

### Several devices

Notes, folders and attachments keep their ids through the import, so two
devices that synced before meet on the new server without duplicates, even
when they sync for the first time at the same moment. Changes a device had not
synced before the update come along with it. If you rename a note or folder
on one device after the update and move it or put it in the trash on another
before they sync, both changes stay. If both devices renamed it, or both moved
it, the later change stays. If the devices already held different names for it
before the update, the one changed last usually stays. A change made after the
update on the device with the older name, a move included, can make that name
the later one.

A deletion does not come along. If you deleted a note or folder for good on one
device, and another device still had it when it updated, that device uploads it
to the new server and it comes back on every device. Delete it again.

Create the account on one device, then sign in to it on the others.

A note that had only ever been saved as plain text, never opened in the editor,
comes over as its text alone. If the devices hold different text for it when
they first sync, because one of them had not synced a change yet, both texts
are kept. The version changed last stays in the note, and the other becomes a
copy titled `<title> (conflict, <date>)`, where the date is when that version
last changed. Adding a tag changes the note too, so the older text can stay in
the note when its device tagged the note after the import. Delete the copy once
you have taken what you need from it. This also happens when you edit
such a note on one device after the import but before that device first syncs.

## Updating a household or team

Everyone who uses a sync server has to move to 0.5 with it. The order is up to
you. Either way, sync stops for each person until both their app and the server
run 0.5. Notes stay on the device in between and sync once both sides are
updated.

Server first. A device that still runs 0.4 stops syncing. It stays signed in
and keeps its notes and folders, shared ones included. Automatic sync fails
without a word, so the app looks as if it still syncs. **Sync now** shows an
error that ends in "Update the app to connect." Signing in or creating
an account from 0.4 fails with "This server uses a newer protocol. Update the
app to connect." Update the app. It imports its notes, and the person creates their
account again or signs in to it.

Apps first. Each 0.5 app imports its notes and then says the server has to be
updated. Once it is, each person creates their account again.

Keep the gap short. Tell everyone the day, update the server, and have them
update their apps right after. Then:

1. Each person creates their account on the 0.5 server, then signs in on
   their other devices, as in [Several devices](#several-devices).
2. Owners share their folders again.
3. Members accept the invitations. Each member's copy of a folder becomes the
   shared folder, as [Shared folders](#shared-folders) describes.

For the server side, see
[Server administration](server-administration.md#upgrading).

## Backups from 0.4

0.5 can't read a backup made by 0.4 and refuses it. Restore it in 0.4.0 and let
0.5 import the result:

1. Go back to 0.4.0, as [Going back to 0.4](#going-back-to-04) describes.
2. Restore the backup there with **Restore this vault**, not **Merge missing
   items**, and choose **Restart now**. Check that the restored vault opens.
3. Update to 0.5 again. The first start imports the restored vault as described
   above.

Or export the notes as Markdown from 0.4 and
[import](import.md) them into 0.5. They arrive as new notes in a new folder,
not as the vault they came from.

## Going back to 0.4

0.4 can't open the database 0.5 made, and you shouldn't start 0.4.0 on it. On
the desktop, the old database is still there. The first start imported every
vault, so do steps 3 and 4 in the data folder of each vault you take back:

1. Make a backup in 0.5 and export anything you wrote or changed since the
   update. It does not go back with you, and 0.4 can't read the backup, but it
   keeps your 0.5 work if you update again.
2. Quit Mindstream.
3. In the vault's data folder, move `mindstream.db` somewhere else, along with
   `mindstream.db-wal` and `mindstream.db-shm` if they exist.
4. Rename the `mindstream-obsolete-…db` file to `mindstream.db`. If files with
   the same name and `-wal` or `-shm` at the end sit next to it, rename them the
   same way.
5. Install Mindstream 0.4.0 and start it.

A 0.4 app needs a 0.4 server. If your server runs 0.5 already, ask its
administrator whether they kept the old server's data. Without it, 0.4 can only
work on its own.

On Android, an older version can't be installed over a newer one. Uninstalling
0.5 deletes its data and the kept old database. Make a backup in 0.5 first and
save it outside the app. Then uninstall, install 0.4.0, and restore the backup
you made in 0.4 before the update.

## A vault older than 0.4.0

The import reads vaults from 0.4.0 only. A vault last opened in an older
version is left as it was, and the app says so. To bring it over:

1. Quit Mindstream.
2. In the vault's data folder, move `mindstream.db` and its `-wal` and `-shm`
   files aside, and rename the `mindstream-obsolete-…db` file the message named
   to `mindstream.db`, with its own `-wal` and `-shm` files, as in
   [Going back to 0.4](#going-back-to-04).
3. Install Mindstream 0.4.0, open the vault once, and quit it.
4. Install 0.5 again and start it. It brings the notes over as described above.

## Browser and Android

The [web demo](../README.md#web-demo) imports its 0.4 notes the same way on the
first visit after it updates. It has no sync or sharing, so nothing else on this
page applies to it, and the old database can't be renamed back by hand.

New in 0.5, the sync server also hosts the browser app: open the server's
HTTPS address in a browser, see the
[self-hosting quick start](self-hosting.md). It signs in to that server only,
syncs and shares folders. 0.4 had no browser app there, so it holds no 0.4
notes and imports nothing. Sign in with the account you made on the 0.5 server,
and the notes your devices uploaded after their import arrive. A shared folder
arrives once you accept its invitation there or on another device. The first
vault in a browser starts with a few sample notes, and they upload to your
account like any other notes at the first sync. Delete them if you don't need
them. The account's **Security** settings, such as two-factor setup and backup
codes, need the installed app, see
[Sync and sharing](sync-and-sharing.md#connecting-a-vault).

On Android, the first start imports only the vault the app opens, behind the
screen that says your notes are being brought over. Each other vault imports the
first time you switch to it. The data folder can't be opened, so the steps
above that move or rename files don't work there. Make a backup in 0.4 before
you update.

## Changes you may notice after the update

- A note or folder the app can't read, for example one damaged on the server,
  no longer stops sync. The app sets it aside, marks it in the file tree and
  offers to recover it from the server's history. See
  [How sync works](sync-and-sharing.md#how-sync-works).
- A note keeps its id when it is deleted and an offline edit brings it back,
  so links and open tabs keep working. An edit to a note someone moved to a
  place you can't follow becomes a copy titled `<title> (conflict, <date>)`,
  and an open tab moves to the copy. See
  [Known limitations](known-limitations.md#a-deleted-note-comes-back-if-another-device-edited-it-offline--by-design).
- The server, not the person who shared it, says who owns a shared folder. A
  member can no longer appear as its owner.
- Journal finds a daily note by a mark it puts on the note, so renaming or
  moving one no longer loses it. Daily notes from 0.4 have no mark and show as
  ordinary notes. Opening the daily note for one of their days creates a new
  one, so copy over what you need, or keep using the old note.
- Favourites belong to your account. Starring a note in a shared folder no
  longer stars it for everyone in the folder, and you can star notes in a
  folder you may only view.
- A link to a note that is in the trash, deleted for good, or not available to
  you shows an icon, and its tooltip says what the app knows about the note. A
  note in the trash opens read-only.
  See
  [Known limitations](known-limitations.md#a-link-to-a-note-you-cant-see-looks-like-one-to-a-missing-note).
- A note with content this version doesn't know, written by a later version,
  opens read-only with a banner that asks you to update. The app no longer
  deletes that content when you open the note.
- With KaTeX math turned off in the editor settings, a note with inline
  formulas opens read-only and asks you to turn math on. In 0.4, opening such a
  note dropped the formulas, and the next edit saved and synced the loss.
- Each shared folder keeps its own copy of an attachment. When you move a note
  into or out of a shared folder and another note still shows one of its
  images, your vault and the shared folder each hold a copy, and both count
  toward storage on the server. A link to an attachment copied by hand from a
  note in another shared folder, or between your vault and a shared folder,
  shows nothing unless the note's side already holds a copy. See
  [Known limitations](known-limitations.md#an-attachment-shows-only-in-its-own-folder--by-design).
