# Importing notes

**Settings → Data & Backup → Backup, import & export → Import notes** brings
notes from another app into the vault. It works in the desktop app and the
browser, but not yet in the Android app.

## Running an import

1. Select **Choose a folder** for an Obsidian vault, a Joplin folder export or
   any folder of Markdown files. Select **Choose a file** for an Evernote
   `.enex` or a Joplin `.jex` export.
2. Check the **Format** the app detected, and change it if it guessed wrong.
3. Name the folder the import creates under **Import into a new folder
   called**. The app suggests the source's name, with a number added if the
   vault root already has a folder by that name. Pick its parent under
   **Inside**. The default is **Vault root**.
4. Pick what happens to links to missing notes and to attachments (both
   below), then choose **Import**.

Everything lands in that one new folder, so trashing it undoes the import.
Importing into a shared folder needs **Can edit**, and everyone with access sees
the imported notes.

The import skips folders whose names start with a dot, such as Obsidian's
`.trash`, and folders named `node_modules` or `__MACOSX`.

While the import runs you can read your notes, but the app saves, syncs and
changes nothing else until it finishes. **Stop** cancels it, and then nothing is
imported. When it finishes, a summary counts the notes, folders, links and
attachments it brought in, and anything it skipped or could not read.

## Formats

| Format                           | Pick     | Detected by                               |
| -------------------------------- | -------- | ----------------------------------------- |
| Markdown folder                  | a folder | any folder that matches nothing else      |
| Obsidian vault                   | a folder | a `.obsidian` folder                      |
| Joplin (RAW folder)              | a folder | Joplin's metadata at the end of each item |
| Joplin (.jex export)             | a file   | the `.jex` extension                      |
| Joplin (Markdown + front matter) | a folder | a `_resources` folder                     |
| Evernote (.enex)                 | a file   | the `.enex` extension                     |

An Obsidian vault without its `.obsidian` folder is detected as a Markdown
folder. Switch the format to **Obsidian vault**. A Markdown folder import leaves
`[[links]]` and `![[embeds]]` as text and does not read inline `#tags`.

### What each part becomes

| Source                                                                   | Becomes                                    |
| ------------------------------------------------------------------------ | ------------------------------------------ |
| Folder, Joplin notebook                                                  | Folder                                     |
| `.md` file, Joplin note, Evernote note                                   | Markdown note                              |
| Front matter `title`, or a `# Heading` as the first line of text         | Note title (the file name if neither)      |
| Front matter `tags`, Obsidian inline `#tags`, Joplin tags, Evernote tags | Tags                                       |
| Front matter `created` and `modified`, Joplin and Evernote timestamps    | Note dates                                 |
| Images and other linked files                                            | Attachments                                |
| Evernote checkboxes                                                      | Task list items                            |
| Evernote encrypted text                                                  | A line saying the content was not imported |

Front matter also counts `date` and `created_at` as the created date, `updated`
and `updated_at` as the modified date, and `tag` and `alias` like `tags` and
`aliases`. A Markdown file without a modified date gets the file's own
modification time.

## Links

The app turns links between imported notes into note links. Matching ignores
case. It matches each link target against these, strongest first:

1. The source's own ID: Joplin's `:/<id>`, or an Evernote note ID when the
   export has one.
2. The full path within the source, with or without the extension.
3. The file name alone, with or without the extension. This is how Obsidian's
   short links resolve.
4. The note title, and any front matter `aliases`.
5. The title with separators and punctuation ignored, so `Foo_Bar`, `foo-bar`
   and `Foo Bar` match. Wiki exports need this.

A stronger match wins, and within one level the first note found wins. Two notes
called `Index.md` in different folders both claim "index", and a short link
reaches only the first one found. A link written `Archive/Index.md` still
reaches the one in `Archive`.

### Links to notes that are not in the import

**Links to notes that aren't in the import** has two choices:

- **Leave as plain text**, the default. The link text stays and the link goes.
  Pick this for a wiki export, which can point to far more pages than it holds.
- **Create an empty note to link to**, as Obsidian does when you click such a
  link. The app creates one empty note per missing target, however many notes
  point to it, at the top of the import folder.

A Markdown link to a file that does not exist stays as written, since it may
point somewhere outside the vault.

## Attachments

**Import images and attachments** is on by default. **Skip attachments larger
than** sets a limit per file, from 1 MB to 200 MB, 25 MB by default. A skipped
file's links stay as they were, and the summary counts it.

File names can hold spaces, brackets and percent signs. A Markdown link finds
its file whether the name is written as it is, as in
`![](Pasted image 1.png)`, encoded as `Pasted%20image%201.png`, or inside
`<…>`.

Reference links (`![photo][1]` with `[1]: photo.png` below) and pictures written
as HTML (`<img src="photo.png">`) bring in their files too. A picture from an
`<img>` loses its width and height, and so does an Obsidian embed.

If a note names a file that the import can't find or read, the summary counts it
as **named in a note but not found**, once per note. This covers every picture,
and links whose name ends in a common file type such as `.pdf`. A web address
does not count. A Markdown link stays as written. An Obsidian embed or
`[[link]]` becomes plain text, and no empty note is created for it.

The app stores identical files once, whether they repeat within the import or
are already in the vault. It never shares one copy between a shared folder and
the rest of the vault, so a private file does not reach the people you share
with.

## Known limitations

Links between Evernote notes, Obsidian embeds and canvases, and some duplicate
attachments have limits. See [Known limitations](known-limitations.md#import).
