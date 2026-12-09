# Templates

Create new notes from templates you author yourself — there are no built-in
templates.

## Choosing template sources

Set either (or both) under **Template sources**:

- **Template folder** — every note inside the chosen folder (at any depth)
  becomes a template.
- **Template tag** — every note carrying the chosen tag becomes a template.

Both are pickers. If the folder is later deleted or trashed, the setting
clears itself. The tag stays chosen even while no note carries it.

Templates work with any kind of note — a Markdown note, a Kanban board, or a
kind a plugin adds, such as a Typst document. This pairs especially well with
Typst: keep a fully styled `.typ` document as your template and stamp out new
ones with the placeholders already filled in.

## Using a template

**New from template** appears only when the chosen folder or tag contains at
least one template note outside the trash. Configure sources in
**Settings → Plugins → Templates** and add a note there to make it available.

Open **New from template** (the file-tree toolbar button, or the mobile create
menu) and pick one. A new note is created from the source note's title and body,
and it keeps the **same kind** as the template — pick a Typst document and you
get a Typst document. It also gets the template's tags, except the template tag.

## Removing it

Disable this plugin to remove the **New from template** button entirely.
