<div align="center">

<img src="src-tauri/icons/128x128@2x.png" alt="" width="96" height="96">

# Mindstream Notes

Local-first notes with handwriting, PDFs and boards, and encrypted sync through
a server you host yourself.

[![Latest release](https://img.shields.io/github/v/release/jannikgohr/mindstream-notes)](https://github.com/jannikgohr/mindstream-notes/releases/latest)
[![codecov](https://codecov.io/gh/jannikgohr/mindstream-notes/branch/main/graph/badge.svg)](https://codecov.io/gh/jannikgohr/mindstream-notes)
[![Licence: MIT or Apache-2.0](https://img.shields.io/badge/licence-MIT%20or%20Apache--2.0-blue)](#licence)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/screenshot-dark.png">
  <img src="docs/images/screenshot-light.png" alt="Mindstream Notes with a roadmap note open. Folders and notes are in the left sidebar, the note has a checklist, a table and links to other notes, and the right panel shows its tags, outline, history and links.">
</picture>

Your notes live on your device, and the app works without an account. Sync is
optional and end-to-end encrypted. There is no hosted service.

The app runs on Windows, Linux and macOS 14 or later. Android is a work in
progress. The project is under active development, so expect sharp edges.

## Web demo

[Try the web demo](https://jannikgohr.github.io/mindstream-notes/) without
installing anything. Edit the sample notes or create your own. Notes stay in
your browser until you or the browser clears the site's data, and **Reset
demo** starts over with the samples. **Back up now** saves your notes to a file
that the [app](#install) can restore. For sync, use the app or
[run your own server](docs/self-hosting.md), which hosts the same web app with
sync.

## Features

- **Several kinds of note.** Markdown notes in a rich-text editor, handwritten
  notes, drawing canvases, Kanban boards, and PDFs you can highlight, comment
  on, draw on and sign. The Typst plugin adds Typst documents with a preview.
- **Links between notes.** `[[wikilinks]]`, backlinks, tags, search, an outline
  of every note and a graph of how they link.
- **History and backups.** Each device keeps earlier versions of every note,
  for 90 days unless you change it. Deleted notes go to the trash first, and a
  backup holds a whole vault.
- **Sync on your own server.** Encrypted sync, shared folders, editing together
  live, and `@mentions` of the people a note is shared with.
- **Import and export.** Bring notes in from Markdown folders, Obsidian, Joplin
  and Evernote, and export every note type.
- **Spelling and grammar.** Spell checking with dictionaries you download in
  the app, or the browser's own checker in the web app. Grammar checking
  through a LanguageTool server in the installed app.
- **Plugins.** Core plugins add a journal, templates, callouts and handwriting
  recognition. Write your own in Rust or TypeScript. They run as sandboxed
  WebAssembly components.
- Several vaults side by side, and an English and German interface.

## Install

Download the app from the
[releases page](https://github.com/jannikgohr/mindstream-notes/releases). To
sync between devices, set up the server with the
[self-hosting quick start](docs/self-hosting.md).

If you used 0.4, update to 0.5.1 first and start it once: it brings your
notes over, and later versions no longer read 0.4 data.
[Moving to 0.5](https://github.com/jannikgohr/mindstream-notes/blob/v0.5.0/docs/moving-to-0.5.md) says how, with your devices, shared folders and
server. 0.4 and 0.5 can't sync with each other.

## Documentation

The [documentation index](docs/README.md) lists every guide. Good places to
start:

- [Sync and sharing](docs/sync-and-sharing.md), once you have a server
- [Importing notes](docs/import.md) from other apps
- [Backup and restore](docs/backup-and-restore.md)
- [Known limitations](docs/known-limitations.md), worth a read before filing a
  bug about sync or history
- [Plugins](docs/plugins.md), and [writing your own](docs/plugin-development.md)

## Development

Install the prerequisites in [docs/BUILDING.md](docs/BUILDING.md) first. It
also covers the other dev modes and the release builds.

```shell
pnpm install       # also installs the git hooks
pnpm tauri-dev     # the desktop app
pnpm dev           # the browser app, which also needs Clang and wasm-bindgen
pnpm dev:fixtures  # the browser UI on sample data, without the Wasm build
pnpm dev:qa        # the browser app with a test vault you can reset
```

[CONTRIBUTING.md](CONTRIBUTING.md) has the commit conventions, hooks and tests.
Architecture, design notes and test docs are in the
[internal documentation](docs/internal/README.md).
[Browser support](docs/internal/browser-support.md#github-pages-demo) covers
running and deploying the web demo.

## Licence

The app is available under the [MIT](LICENSE-MIT) or the
[Apache 2.0](LICENSE-APACHE) licence, at your option. The sync server in
[`backend/server/`](backend/server) is under the
[AGPL-3.0-only](backend/server/LICENSE), and a few vendored parts keep their own
licences. [REUSE.toml](REUSE.toml) gives the licence of every file. The fonts,
data, compiled code and libraries from others that the builds carry are listed
with their licences in [THIRD-PARTY-NOTICES.txt](static/THIRD-PARTY-NOTICES.txt),
which every build ships and Settings → About links, and the server's in
[its own file](backend/server/THIRD-PARTY-NOTICES.txt).
