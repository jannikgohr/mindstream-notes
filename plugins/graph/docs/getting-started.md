# Graph

**Open graph view** shows your whole vault as a graph in a tab. Notes are dots
and tags are rings. Lines join a note to the notes it links to and to its tags.
The more links a note has, the bigger its dot. Find **Open graph view** in the
command palette, give it a shortcut under **Settings → Hotkeys**, or use its
button in the **Local graph** view.

**Local graph** in the sidebar shows the open note and the notes and tags near
it, and follows you as you switch notes. While the whole vault is in front, it
stays with the note you had open before.

- Click a note to open it.
- Click a tag to see only the notes near it. **Show the whole vault** in the
  tab, or **Back to the open note** in the sidebar, goes back.
- Drag a note to move it, and scroll to zoom. To move the view, drag the
  background, or drag anywhere with the middle or right mouse button. Names
  appear as you zoom in, the biggest notes first.
- Point at a note to highlight what it's linked with.
- The whole vault grows into place when you open it, oldest note first, unless
  your system is set to reduce motion. **Replay how the graph grew**, the play
  button in the top right corner, shows it again in either graph.

On a phone, the graph button above your notes opens the whole vault. Tap a note
to highlight what it's linked with, then **Open** to open it. Drag with one
finger to move the view and pinch to zoom. To move a note, rest your finger on
it for a moment before dragging. Phones have no local graph yet.

Links are the links to other notes in a Markdown note's text, such as those
made with `[[`. Other kinds of notes add no links.

## Settings

**Graph settings**, the slider button in the graph's top right corner, opens
the settings beside the graph. They are the same settings as in
**Settings → Plugins → Graph**, and both graphs share them.

Filters:

- **Show only notes with**: text to look for in a note's title, folder or
  tags. Empty shows every note.
- **Show tags**: whether tags are drawn, linked to their notes.
- **Show unlinked notes**: whether notes with no links are drawn. While
  **Show tags** is on, a tag counts as a link.
- **Link depth around the open note**: how far the local graph, or the graph
  around a clicked tag, reaches, from 1 to 5. 1 shows only what is linked
  directly.

Colours:

- **Colour notes by**: the top-level folder (the default), the first tag in
  alphabetical order, or nothing. If there is only one top-level folder, the
  folders inside it count instead.
- **Colour links by direction**: around the note you point at, and around the
  open note in the local graph, notes it links to, notes that link to it and
  notes that do both each get their own colour. A legend names them.

Forces, each in percent of the usual:

- **Pull to the centre**: how tightly the graph is drawn together.
- **Push apart**: how hard notes push each other away.
- **Link pull**: how hard a link pulls its two notes together.
- **Link length**: how long a link wants to be.

In the **Graph settings** panel, **Presets** keep a set of these settings under
a name. Type a name and press **Save**, then pick the preset from the list to
bring its settings back. If you change a setting while a preset is in use, the
list marks it as changed. The save button beside it writes the change into the
preset, the pencil renames it and the bin deletes it. **Defaults** in the list
and **Reset to defaults** put every setting back.

## Removing it

Disable this plugin to remove the graph from the sidebar and close its tab.
Your notes and their links stay as they are.
