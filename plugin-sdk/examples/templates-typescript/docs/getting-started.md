# Templates

This example plugin rebuilds the core Templates plugin's **New from template**
menu in TypeScript. It installs beside Templates without replacing it, with its
own settings and its own **New from template** entry. With both plugins on, the
two entries look the same.

A template is one of your own notes. Making a note from it copies its title,
body and kind, and fills in placeholders such as `{{date}}` (see
**Placeholders**).

## Choosing your templates

In **Settings → Plugins → Templates (TypeScript example) → Template sources**,
set either or both:

- **Template folder**: every note in this folder, at any depth, is a template.
- **Template tag**: every note with this tag is a template.

If you move the folder to the trash, the setting clears itself, and restoring
the folder does not set it again. While the folder is out of reach, such as
in a share you lost for a while, the setting stays and reads **Folder not
available**.
The tag stays set even while no note has it.

A template can be any kind of note, such as a Markdown note, a Kanban board or
a Typst document. The new note is of the same kind.

## Making a note from a template

**New from template** in the **More actions** menu above the file tree lists
your templates once the folder or tag holds a note. Right-click a folder and
pick it there to make the note in that folder. The new note always opens.

This example's templates don't appear in the command palette or the phone's
create menu, and its **Open new template notes** setting has no effect.

The app fills placeholders through the core Templates plugin, so keep that
plugin enabled, or making a note fails.

The new note gets the template's tags, minus the core Templates plugin's
template tag. Unless both plugins use the same tag, this example's
**Template tag** stays on the new note and makes it a template too.

## Removing it

Disable this plugin to remove its **New from template** entry.
