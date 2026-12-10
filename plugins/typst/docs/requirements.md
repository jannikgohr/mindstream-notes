# Requirements

On desktop, the plugin runs Typst programs installed on your computer. The app
doesn't include them.

## Install `typst`

Install the [`typst`](https://github.com/typst/typst) command-line program,
for example:

- macOS: `brew install typst`
- Windows: `winget install --id Typst.Typst`
- Any system with Rust: `cargo install --locked typst-cli`

The plugin compiles your source with it, shows the result as the preview and
uses it for the **PDF**, **PNG pages** and **SVG pages** exports.

Without `typst`, those three exports stay in the **Export** menu but fail with
an error, and **Typst source** still works. With neither `typst` nor
`tinymist`, Typst documents open as source only, with no preview.

## Add `tinymist` for a faster preview

With [`tinymist`](https://github.com/Myriad-Dreamin/tinymist) installed, the
preview updates as you type, and clicking in the preview moves the cursor to
that spot in the source. It shows the preview even without `typst`. Without
`tinymist`, the plugin recompiles the whole document with `typst` shortly
after you stop typing.

## Check that the app finds them

**Native tools** in this plugin's settings lists both programs. **Check** shows
**Found on PATH** with the file it found, or **Not found on PATH**.

The app looks in the folders on the `PATH` it was started with, which can
differ from your terminal's. If **Check** can't find a program your terminal
finds, start the app from that terminal.

## Other platforms

- Android: Typst documents open as source only, with no preview. **PDF**,
  **PNG pages** and **SVG pages** fail with an error.
- Web app: a Typst compiler is built in, so you don't install anything. It
  downloads the first time you preview a document, and handles the preview and
  all exports. It has only Typst's own fonts, documents can't use packages or
  other files, and there is no `tinymist` preview.
