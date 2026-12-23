# Typst

This plugin adds Typst documents, notes written in [Typst](https://typst.app)
markup with a preview of the typeset pages beside the source. On desktop, the
preview and most exports need Typst programs on your computer; see
**Requirements**.

The plugin is off by default, and you turn it on once per vault: in
**Settings → Plugins**, turn on **Enable in this vault** for it.

## Creating a Typst document

Pick **Typst document** in the **More actions** menu above the file tree, or
right-click a folder and pick it there. On a phone, it's in the create menu. You
can also run **New note from Typst document** from the command palette.

A new document starts with a heading and a line of text you can replace.

To start from your own layout, put a Typst document in the Templates plugin's
**Template folder** or give it its **Template tag**. Notes made from it are
Typst documents too, with placeholders such as `{{title}}` and `{{date}}`
filled in.

## View modes

Switch views with the view-mode button in the editor:

- **Live Preview** shows the typeset document only.
- **Source** shows the Typst source only.
- **Split** shows both side by side. In a narrow window, the preview goes
  below the source.

In **Settings → Plugins → Typst → Editor**:

- **Default view mode** sets the view a document opens in. It is **Split** by
  default, and applies on this device only.
- **Partial rendering**, on by default, draws only the pages in view, which
  keeps scrolling smooth in long documents. It works with `tinymist` only and
  takes effect the next time a preview opens.

If the editor says `typst` wasn't found, install it and press **Recheck**.

## Toolbar

The editor toolbar writes Typst syntax:

- **Bold** wraps the selection in `*…*`.
- **Italic** wraps it in `_…_`.
- **Text → Heading 1** inserts `= `.
- **List → Bullet list** inserts `- `.
- **Advanced → Math** wraps the selection in `$ … $`.

## Exporting

Right-click the document in the file tree and choose **Export**:

- **PDF** saves the typeset document.
- **PNG pages** and **SVG pages** save one image per page, in one ZIP file when
  there are several. Documents over 1000 pages can't be exported as images.
- **Typst source** saves the `.typ` file. It works without `typst`.
