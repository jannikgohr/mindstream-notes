# Plugins

Plugins add features to Mindstream Notes: new kinds of note, export formats,
toolbar buttons, sidebar views, Markdown syntax, and spelling and grammar
checks. Seven core plugins come with the app. To write your own, see [Writing
plugins](plugin-development.md).

## Managing plugins

**Settings → Plugins** lists every plugin and marks it **Core** or
**Third-party**. The switch beside a plugin turns it on or off in this vault.
The buttons beside it open **View documentation**, **Permissions**, **Plugin
settings** and **Plugin hotkeys**.

**Permissions** lists what a plugin may do beyond its own files, such as read
the titles and tags of your notes or run a program on your computer.

Core plugins ship inside the app and need no approval. A third-party plugin
can't use a core plugin's ID.

## Installing a plugin

Installing works in the desktop app, not in the browser or the Android app.

1. Choose **Settings → Plugins → Install or update from folder…** and pick the
   folder that holds the plugin's `manifest.json`. The plugin is now installed
   for every vault on the device, but runs in none of them.
2. In each vault that should use it, read its **Permissions** and choose
   **Approve in this vault**.

Until a vault approves it, a plugin adds nothing to that vault and runs no code
there. After that, its switch turns it on and off.

## Updates and signatures

Install a new version the same way, with **Install or update from folder…**.
Each third-party plugin shows whether it is **Signed**, **Unsigned** or has an
**Invalid signature**. A signature shows that a new version comes from the same
author as the one you approved.

A new version keeps its approval only if the same author signed it and it asks
for no new permissions. Anything else, whether an unsigned change, another
author's signature or a new permission, stops the plugin from loading until you
review it and approve it again. A notification names the plugins that are
waiting.

If a plugin's files change after you approved them, it stops loading until you
approve it again.

## Removing a plugin

The bin icon beside a third-party plugin, **Remove from device**, removes it
from every vault on the device. The confirmation names those vaults. The app
keeps the plugin's settings and data. If you install it again later, every vault
has to approve it again, even when the files are identical.

## Plugin data on notes

A plugin with permission to store data on notes keeps that data as part of the
note. It syncs to your other devices and to everyone the note is shared with,
and it stays when you turn the plugin off or remove it.

**Plugin data** in **Note details** lists every plugin that keeps data on the
note, with its size, whether the plugin is installed or not. The **×** beside a
plugin removes its data from that note, and that change syncs too. With **Can
view** on a shared folder, you see the list without the **×**.

## The core plugins

Each plugin's **View documentation** explains how to use it. In the browser,
every core plugin except LanguageTool is available.

| Plugin                                      | Default | Can access                                                                  |
| ------------------------------------------- | ------- | --------------------------------------------------------------------------- |
| Callouts                                    | on      | Nothing                                                                     |
| Graph                                       | on      | Titles, tags and folders of your notes                                      |
| Journal                                     | on      | Titles, tags and folders of your notes; creates notes; stores data on notes |
| Templates                                   | on      | Titles, tags and folders of your notes; creates notes                       |
| Typst                                       | off     | Creates notes; runs `typst` and `tinymist` on your computer                 |
| Handwriting recognition (OpenAI-compatible) | off     | Handwritten pages; stores text in notes; sends pages to a server            |
| LanguageTool                                | off     | Adds a text checker; the app sends note text to a server                    |

### Callouts

Shows blockquotes that start with a type in brackets, such as `> [!note]` or
GitHub's `> [!WARNING]`, as coloured boxes in Markdown notes. The note still
holds a plain blockquote, so turning the plugin off changes nothing in your
notes.

### Graph

Draws your notes, their tags and the links between them as a graph, for the
whole vault in a tab or around the open note in the sidebar. The app works out
the links itself, so the plugin never reads what your notes say.

By keyboard, press Tab until the graph has the focus. The arrow keys go from
note to note, Enter opens one and Escape leaves the graph. A screen reader reads
out each note's name and how many links it has.

### Journal

A month calendar in the sidebar with a daily note for each day, and the other
notes you created or edited that day. Journal marks each daily note it creates
with its day, which is data on the note, so it finds the note again after you
rename or move it. Daily notes from before 0.5 have no mark and count as
ordinary notes. Turning Journal off keeps your daily notes.

### Templates

Turns notes from a folder or with a tag you pick into templates, and adds **New
from template** to the file tree. It brings no templates of its own.

### Typst

Adds Typst documents, which show Typst source with a preview beside it and
export as PDF, PNG or SVG. In the desktop app the preview and those exports need
the `typst` program installed on your computer, and the live preview with
click-to-source also needs `tinymist`. Without them, as on Android, you can
still edit the source and export it as a `.typ` file.

The browser has Typst built in and needs no programs. It downloads about 37 MB,
or 16 MB from a server that compresses it, the first time it renders a Typst
document, and keeps it for offline use. It has Typst's own fonts but not your
computer's, and cannot use Typst packages, other files or the live preview with
click-to-source.

### Handwriting recognition (OpenAI-compatible)

Reads the handwriting in your handwritten notes with a vision model on a server
you choose, such as Ollama on your own computer, so search finds a note by what
you wrote. It sends an image of each changed page to that server and nowhere
else. The text it reads is stored in the note and syncs with it.

Turn it on for one device only. Two devices that both have it on read the same
pages twice. In the browser, the server must allow the page's origin (CORS), and
a page served over HTTPS can only reach an HTTPS server or one on the same
computer.

### LanguageTool

Checks grammar and style, and by default spelling too, through a LanguageTool
server: one you run, or the hosted service. It checks nothing until you enter a
**Server URL** in its settings. From then on the app sends your note text to
that server on every check, so running your own server is the private choice.
