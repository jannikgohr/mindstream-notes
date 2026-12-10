# Plugins

Plugins add features to Mindstream Notes: new kinds of note, export formats,
toolbar buttons, sidebar views, Markdown syntax, and spelling and grammar
checkers. Seven come with the app, and you can install others from a folder. To write your own, see
[Writing plugins](plugin-development.md).

## Core and third-party plugins

**Settings → Plugins** lists every plugin and marks it **Core** or
**Third-party**.

- **Core** plugins ship inside the app and are trusted like the rest of it.
- **Third-party** plugins are the ones you install. They do nothing until you
  approve them, and the app checks that their files have not changed since.

A third-party plugin can never replace a core plugin, even one that uses the
same ID.

## Installing a plugin

Choose **Settings → Plugins → Install or update from folder…** and pick the
folder that holds the plugin's `manifest.json`. The plugin is then installed for
every vault on the device, but each vault decides on its own whether to use it:

1. Read its **Permissions**: what it may do beyond its own files, such as read
   the titles and tags of your notes or run a program on your computer.
2. Choose **Approve in this vault**.
3. From then on, the plugin's switch turns it off and on in this vault.

Until a vault approves it, a plugin adds nothing to that vault and runs no code
there. The buttons beside each plugin open its documentation, its settings and
its hotkeys.

## Updates and signatures

Install a new version the same way, with **Install or update from folder…**.
Each third-party plugin shows whether it is **Signed**, **Unsigned** or has an
**Invalid signature**. A signature shows that a new version comes from the same
author as the one you approved.

A new version keeps its approval only if it is signed by that author and asks
for no new permissions. Anything else, whether an unsigned change, another
author's signature or a new permission, stops the plugin from loading until you
review and approve it again. A notification lists the plugins that are waiting.

The app checks a plugin's files each time it runs the plugin, so files changed
after you approved them are never run under that approval.

## Removing a plugin

**Remove from device** removes a plugin from every vault on the device, and the
confirmation lists those vaults. Its settings and data are kept, and anything it
is already doing finishes first. If you install it again later, every vault has
to approve it again, even when the files are identical.

## Plugin data on notes

A plugin with the note data permissions can keep its own data on a note. The
data is part of the note: it syncs to your other devices and to everyone the
note is shared with. It stays when you disable or remove the plugin.

The note's details list every plugin that keeps data on it under **Plugin
data**, with its size, installed or not. The **×** next to a plugin removes its
data from that note. That is a change to the note, so it syncs too. Notes in a
folder shared with you read-only show the data without the button.

## The plugins that come with the app

The browser version has Callouts, Graph, Handwriting recognition, Journal,
Templates and Typst. LanguageTool and plugins you install need the app.

### Callouts

On by default. Shows blockquotes that start with a type in brackets, such as
`> [!note]` or GitHub's `> [!WARNING]`, as coloured boxes in the Markdown editor.
Known types show an icon in place of the marker until the cursor enters the
callout's first line. The note still holds a plain blockquote, so turning the plugin off changes
nothing in your notes. Its documentation lists the types and their colours.

### Graph

Draws your notes, their tags and the links between them as a graph, like
Obsidian's graph view. **Open graph view**, from the command palette or the
**Local graph** sidebar view, opens the whole vault as a tab. **Local graph**
in the sidebar shows the open note and the notes near it. Click a note to open
it, click a tag to see only its notes, drag to move notes or the view, and
scroll to zoom. The button in the graph's corner opens its settings beside it:
filters, colours, the forces of the layout, and presets to keep a set of them
under a name.

It can read the titles, tags and folders of your notes. The app finds the
links itself, so the plugin never reads what your notes say.

### Handwriting recognition (OpenAI-compatible)

Off until you turn it on. Reads the handwriting on your ink pages with a vision
model on a server you choose, such as Ollama on your own computer, and stores
the text with the note, so search finds the note by what you wrote. In its
settings, enter the server URL, a model that reads images and, if the server
needs one, an API key. **Recognized text** in an ink note's menu shows what was
read from each page, and **Remove recognized text** under Settings → Data &
Backup → Search deletes it from every note you can edit.

It sends an image of each changed page to that server and nowhere else. Turn it
on on one device: two devices that both recognize read the same pages twice.
From the browser version, the server must allow the page's origin (CORS).

### Journal

Adds **Journal** to the sidebar, and to the toolbar above the notes in the
mobile app: a month calendar showing which days
have a daily note and how many other notes were created or edited, with that
day's notes listed below. Clicking a day selects it. Double-click a day, or use
**Create daily note**, to open its daily note and create it if needed. The
notes under the calendar have the file tree's note menu without **Move**. You
can star them there, and rename and delete those you may edit.

In its settings, pick the folder daily notes go in, a path format that names
them and can file them in year or month folders, and a note to use as their
template. Journal marks each daily note it creates with its day, so it still
finds one you renamed or moved. Daily notes from before 0.5 have no mark and
count as ordinary notes. Disable it to remove Journal from the sidebar; your daily
notes stay.

It can read the titles, folders and dates of your notes, create notes, and keep
data on them.

### Templates

Turns your own notes into templates; it brings none of its own. In its settings,
pick a **Template folder**, whose notes become templates, a **Template tag**,
whose notes do too, or both. **New from template** in the file tree's toolbar,
or in the create menu on mobile, then makes a note from one, of the same kind as
the template and with its tags, except the template tag. The plugin's
documentation lists the placeholders, such as `{{date}}`, that are filled in
when you do.

It can read the titles, tags and folders of your notes, and create notes.

### Typst

Adds Typst documents: Typst source with a preview beside it, exported as PDF,
PNG or SVG. In the app, the preview and those exports need the `typst` program
on your computer, and the live preview with click-to-source also needs
`tinymist`. Without them, as on Android, a Typst document stays editable as
source, and exporting the source still works. The plugin's documentation says
what to install.

The browser version has Typst built in. It downloads it, about 37 MB, the
first time it renders a Typst document, and keeps it for offline use. It has
Typst's own fonts but not your computer's, and it cannot use Typst packages or
other files.

### LanguageTool

Checks grammar and style, and by default spelling too, through a LanguageTool
server: your own, or the hosted service. It checks nothing until you enter the
server's address in its settings. Your note text goes to that server on every
check, so running your own is the private choice. The plugin's documentation
shows how.
