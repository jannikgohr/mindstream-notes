# Backup and restore

A backup is a ZIP file with one vault in it, plus this device's shared
preferences and custom theme presets. **Back up now** and **Restore from
backup** are in **Settings → Data & Backup → Backup, import & export**.

**Back up now** asks where to save the file. In the browser, the file downloads
instead.

## What a backup holds

- The vault's notes, folders, attachments, custom dictionary words and
  settings.
- Plugin settings, the files plugins have written for the vault, and the
  third-party plugins installed on this device. Core plugins come with the
  app.
- Shared device preferences and your custom theme presets.

These stay on the device: account sessions, API keys and passwords you entered
in plugin settings, window positions, the list of vaults, the list of items sync
could not read, and your approvals of third-party plugins. Enter the API keys
and passwords again on the new device. Downloaded plugin files and dictionaries
stay behind too, and the app downloads them again there.

A backup is not encrypted, and plugin settings and files in it can hold private
data. Keep it as safe as the notes in it.

If a file changes while the app writes the backup, the backup stops and asks you
to try again.

## Restoring a backup

**Restore from backup** opens a backup and shows it next to the current vault:
how many notes, folders and attachments each has, which account each belongs to,
and how much plugin data the backup brings. Then you pick **Restore this vault**
or **Merge missing items**.

### Restore this vault

Restore replaces the vault's notes, settings and plugin data with the backup's.
The app asks to restart and swaps the backup in when it starts again. It keeps a
dated copy of the old data in the data folder, which **Settings → Data & Backup
→ Database → Open data folder** opens. The app never deletes these copies, so
delete them yourself once the restored vault looks right.

You stay signed in on this device. A backup from the account you are signed in
with keeps its sync state. A backup from another account, or from a vault with
no account, loses its sync state, and the restored notes upload to your current
account from scratch.

Every third-party plugin in the restored vault needs your approval again before
it runs, even when this device already has the same version. Other vaults keep
their approvals.

The box that starts **Also import shared device preferences, custom themes** is
unticked at first. When you tick it, the restore adds the shared entries this
device does not have yet. Where both sides have a value, the device keeps its
own setting, theme or plugin. A plugin you removed here stays removed, and a
plugin setting you reset stays reset. Every vault on the device sees these
entries, but the restore changes no other vault's notes.

### Merge missing items

Merge adds the notes, folders and attachments the vault does not have yet. An
added note keeps its tags, its favourite mark and the data plugins keep on it. A
note whose folder is missing lands at the root of the vault. Settings, plugin
files and device preferences stay as they are, and the shared-device option does
not apply. Merge needs no restart.

### Restoring in the browser

The browser restores only the database part of a backup: notes, folders,
attachments, plugin settings and dictionary words. It leaves the vault's
settings, plugin files and device preferences alone, and refuses a backup whose
database part is larger than 1 GB. Before it replaces the vault, it downloads a
backup of your current notes. Check that the download finished, then choose
**Backup saved, replace vault**. The page reloads with the restored vault.

A backup made in the browser holds the same parts and nothing more. Restoring it
in the app leaves the vault's settings, plugin files and device preferences as
they are.

## When a restore fails

The app checks the whole backup before it changes anything. It refuses:

- a damaged file, or one that is not a Mindstream Notes backup.
- a backup from a newer version of the app whose format this one does not
  know. Update the app first.
- a backup that fails its safety checks.
- a backup made before 0.5, which stored notes in a format this version cannot
  read.

To bring over the notes in a backup from before 0.5, restore it in the version
that made it, then start 0.5.1 once, which brings the 0.4 vault over (see
[Moving to 0.5](https://github.com/jannikgohr/mindstream-notes/blob/v0.5.0/docs/moving-to-0.5.md)), and update from there. Later versions no longer read
0.4 data. Or export the notes in the old version and [import](import.md) them
here.

If the app closes or crashes during the restart that applies a restore, it
finishes the restore the next time it starts, before it opens the vault. If it
stops earlier, while it still prepares the backup, the vault stays as it was.
Run the restore again.
