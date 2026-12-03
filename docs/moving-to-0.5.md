# Moving to 0.5

Mindstream 0.5 stores notes in a new format. The first time it opens a vault
from 0.4, it brings the notes over on its own. You don't need to export
anything first.

## What happens on the first start

1. The app moves the old database aside, unchanged, and starts a new one in its
   place.
2. A screen says that your notes are being brought over. It stays until the
   import is done. A large vault with many attachments can take a while. If the
   app is closed in the middle, nothing is half done: the next start does the
   whole import again.
3. When it is done, a message says how many notes, folders and attachments came
   over and where the old data is kept.

The import happens once. Later starts open the new vault as usual.

## Where the old data is

The import never changes or deletes the old database. It stays as a backup:

- **Desktop and Android:** a file named
  `mindstream-obsolete-<date>-<id>.db` in the vault's data folder, next to
  `mindstream.db`. On the desktop, **Settings → Data → Open data folder** shows
  it. Delete it once you are sure everything came over.
- **Browser:** a database named `obsolete-<time>-notes.sqlite3` in this site's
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

## What does not come over

- Version history
- Sync state. The new version needs a sync server that runs 0.5, and uploads
  your notes there when you sign in.
- Shared folder memberships
- Plugins, plugin settings and the custom dictionary. Install the plugins again
  in **Settings → Plugins**.

App settings, such as the theme, language and shortcuts, are not stored in the
vault and are kept as they were.

## Shared folders

Sharing does not carry over. A folder you shared, and a folder someone shared
with you, both come over as plain folders in your vault, with everything in
them. They are private copies now: changes no longer reach the other people,
and theirs no longer reach you. The message after the import names these
folders. Share a folder again to work on it together.

## Several devices

Import on each device, then sign in to the same account on each. Notes, folders
and attachments the devices had synced before keep their ids, so each one
uploads once and the devices match up. Changes a device had not synced before
the update come along with it.

A note that had only ever been saved as plain text, never in the editor, comes
over as its text alone. If the devices hold different text for it when they
first sync, because one of them had not synced a change yet, both texts are
kept. The one changed last stays in the note, so links to it show the newest
text. The other becomes a copy titled `<title> (conflict, <date>)`, where the
date is when that text was last changed. Delete the copy once you have taken
what you need from it. This also happens when you edit such a note on one
device after the import but before that device first syncs.

## A vault older than 0.4.0

The import reads vaults from 0.4.0 and later only. A vault last opened in an
older version is left as it was, and the app says so. To bring it over:

1. Quit Mindstream.
2. In the vault's data folder, move `mindstream.db` somewhere else, and rename
   the `mindstream-obsolete-…db` file the message named to `mindstream.db`.
3. Install Mindstream 0.4.0, open the vault once, and quit it.
4. Install 0.5 again and start it. It brings the notes over as described above.
