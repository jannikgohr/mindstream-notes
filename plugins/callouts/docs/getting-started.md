# Callouts

Callouts are blockquotes whose first line starts with a type in brackets.
Obsidian and GitHub write them the same way:

```markdown
> [!note] An optional title
> The body of the callout.
```

With this plugin on, the Markdown editor draws them as coloured boxes. The note
itself still holds an ordinary blockquote, so nothing changes in the file when
you turn the plugin off: callouts show as plain quotes again.

## Types

The type picks the colour. Leave the title out and the type is shown instead.

Known types also get an icon. While the cursor is outside the callout's first
line, the icon takes the place of `[!type]`. Move the cursor or a selection
into that line, or click the icon, and the marker shows again so you can edit
it. Unknown types keep their marker and get no icon.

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

- A `+` or `-` after the type (`[!tip]-`) is kept in the note, but callouts do
  not fold.
- Callouts show in the Markdown editor. The source view, version history and
  exports show the blockquote as written.
