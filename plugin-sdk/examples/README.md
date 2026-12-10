# Plugin examples

TypeScript versions of two core plugins, to read and to install. They do not
come with the app.

- `templates-typescript/` is the Templates plugin: settings with folder and
  tag pickers, a file-tree button that opens a menu, and template
  placeholders.
- `typst-typescript/` is the Typst plugin: a note kind, exports to PDF, PNG,
  SVG and Typst source, the `typst` and `tinymist` programs used when they are
  installed, and a fallback to the plain text when they are not.

Their ids end in `.typescript`, so they install beside the core plugins. To
build them, from the repository root:

```sh
pnpm install --frozen-lockfile
pnpm plugins:examples
```

Then install an example's folder from **Settings → Plugins → Install or
update from folder…** in the desktop app. For Templates, pick a template
folder or tag in its settings and put a note there. Its button in **More
actions** above the file tree stays hidden until then.
