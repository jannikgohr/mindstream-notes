# Callouts

A callout is a blockquote whose first line starts with a type in brackets,
written the same way as in Obsidian and GitHub:

```markdown
> [!note] An optional title
> The body of the callout.
```

To write one, start a blockquote with `>` and a space, then type the marker, a
space and, if you want one, a title. The Markdown editor draws it as a coloured
box.

The note still holds an ordinary blockquote. Turn the plugin off and callouts
show as plain quotes again, with nothing changed in the note.

## Types

The type picks the colour. Without a title, the box shows the type as its
title, so `[!my-type]` reads "My type".

Known types also get an icon, which stands in for `[!type]` while the cursor is
outside that line. Move the cursor into the line, or click the icon, to edit
the marker. Unknown types keep their marker visible and get no icon.

| Colour | Types                                                                    |
| ------ | ------------------------------------------------------------------------ |
| Blue   | `note`, `info`, `todo`, `abstract`, `summary`, `tldr`, and unknown types |
| Accent | `tip`, `hint`, `important`, `example`                                    |
| Green  | `success`, `check`, `done`                                               |
| Amber  | `warning`, `caution`, `attention`, `question`, `help`, `faq`             |
| Red    | `danger`, `error`, `failure`, `fail`, `missing`, `bug`                   |
| Grey   | `quote`, `cite`                                                          |

Types ignore case, so GitHub's `[!WARNING]` works too.

## Limits

- Callouts don't fold. A `+` or `-` after the type (`[!tip]-`) stays in the
  note for other apps.
- Only the Markdown editor draws callouts. Version history and exports show
  the blockquote as written.
- A backslash doesn't keep a quote plain: `> \[!note]` becomes a callout, and
  the next save drops the backslash. Write the marker as inline code instead.
