# Templates

A template is one of your own notes. Making a note from it copies its title,
content and kind, and fills in placeholders such as `{{date}}` (see
**Placeholders**). There are no built-in templates.

## Choosing your templates

In **Settings → Plugins → Templates → Template sources**, set either or both:

- **Template folder**: every note in this folder, at any depth, is a template.
- **Template tag**: every note with this tag is a template.

If you move the folder to the trash, the setting clears itself, and restoring
the folder does not set it again. While the folder is out of reach, such as
in a share you lost for a while, the setting stays and reads **Folder not
available**.
The tag stays set even while no note has it.

A template can be any kind of note, such as a Markdown note, a Typst document
or a Kanban board with its cards. The new note is of the same kind. While the plugin of a kind is
disabled, its notes are not offered as templates.

A Kanban board, a drawing, a handwritten note or a PDF is copied as it is, so
placeholders on its cards or pages stay as written. In its title they are
filled in.

## Making a note from a template

- **New from template** in the **More actions** menu above the file tree lists
  your templates. It shows once the folder or tag holds a note. **Reorder
  actions** in the same menu can move it into the toolbar.
- Right-click a folder and pick **New from template** to make the note in that
  folder.
- The command palette has **New note from …** for each template, and
  **Insert … into note**, which adds the template's text at the cursor of the
  open Markdown note. Drawings, handwritten notes and PDFs have no text to
  insert.
- On a phone, the create menu lists each template by name.

The new note gets the template's tags, except the template tag, so it doesn't
become a template itself.

**Open new template notes**, on by default and for this device only, decides
whether a note made from a template opens in the editor.

## Removing it

Disabling this plugin removes **New from template** and the templates in the
command palette and create menus. Your template notes stay as they are, and
Journal's **Template** setting stops filling daily notes.
