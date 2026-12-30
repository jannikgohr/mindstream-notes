# The Markdown note editor and what depends on it

The Markdown note editor is Crepe (Milkdown on ProseMirror), bound to a Yjs
document through `y-prosemirror` (`src/lib/components/NoteEditor.svelte`,
`src/lib/editor/crepe-setup.ts`). Much of the app reads a Markdown note
without opening it in that editor. This page lists those places and the rules
they rely on, so that replacing or reworking the editor doesn't break them.

## Two copies of every Markdown note

Each Markdown note is stored twice in its `notes` row:

- **`yrs_state`**: the Yjs document. The editor's content lives in the
  `prosemirror` XML fragment. This is the source of truth: the editor opens it,
  live editing exchanges it, and sync merges it (`yrs_doc::merge_remote`).
- **`body`**: the note rendered as Markdown text. Search, exports, backlinks,
  templates and attachment bookkeeping read this copy.

A classic Markdown note's `yrs_state` is always the editor's fragment, or
nothing for a note no editor has opened yet. A Folio note keeps another
layout, see [Folio notes](#folio-notes-experimental). Other kinds keep other shapes; see
[limitations](limitations.md#edits-that-cant-merge-go-into-a-conflict-copy--by-design).

The editor renders the fragment with Milkdown's serializer (`getMarkdown` in
`NoteEditor.svelte`, from `serializerCtx`). storage-core has a port of that
serializer for the schema the app ships (`markdown_body` in
`src-tauri/storage-core/src/yrs_doc/markdown.rs`), with the editor's default
settings: math on, trailing spaces trimmed except in code blocks. It returns
nothing for content it does not know and for an empty fragment.

The two must agree byte for byte, or devices rewrite each other's bodies.
`yrs_doc/markdown_cases.json` pins them: `src/lib/editor/markdown-body.test.ts`
runs every case through the real editor, and storage-core's tests run them
through the port. An update of Milkdown or the remark packages that changes the
editor's spelling fails the Vitest. Change the port and the cases together.

A save from an editor that missed a sync's update is merged in storage-core,
which writes the body from the merged state, or keeps the stored body when it
cannot render it (see
[limitations](limitations.md#a-save-names-the-revision-it-was-made-from--by-design)).
Every other save stores the editor's own body.

## Where Yjs becomes Markdown

The editor writes `body` in these places only:

- **Saving.** `currentNoteSaveInput` in `NoteEditor.svelte` sends the serialized
  Markdown together with `Y.encodeStateAsUpdate(yDoc)`. The backend stores both
  (`notes::update` in `src-tauri/storage-core/src/notes.rs`).
- **Version history.** Markdown note versions hold the serialized Markdown
  (`captureHistoryMarkdown`), not Yjs bytes.

Markdown notes have no Source or Split view since 0.5.1. It was a second live
editor that crossed back into the document through a debounced Markdown parse
on every edit, and each save, find, merge and reload path had to remember to
flush it first. The ones that forgot lost or reordered text. The Folio plan
makes the same call for its notes. Plugin note kinds such as Typst keep
`SourceEditor.svelte`, because their source text is the document.

Nothing re-renders `body` after a pull. When `sync-completed` reports a pulled
note that is open, `handleSyncCompleted` merges the new state into the live
document with the `REMOTE_SYNC_ORIGIN` origin, and the update handler skips the
save for that origin so the update doesn't bounce back to the other device. So
`body` keeps whatever the pull wrote until the next local edit.

## Where Markdown becomes Yjs

Each of these parses Markdown with the editor's own parser:

- **First open.** A note created with only a body (tray and global-shortcut
  templates, plugins, the importer, `create` with a body) has an empty fragment.
  The editor seeds it from `body` with a fixed client id
  (`seedDeterministicTemplate` in `src/lib/editor/seed-template.ts`), so devices
  that seed independently converge rather than duplicating the text.
  - **TODO**: build the note's Yjs document in Rust when the note is created
    or its text changes outside the editor. Rust cannot do that today because
    only the editor's parser turns Markdown into the `prosemirror` fragment.
    Once it can, no note syncs without a document, the fixed client id goes,
    and a body-only save no longer leaves the editor to seed from `body` again.
- **Demo notes** (`src/lib/onboarding/demo-notes.ts`) build their state up
  front. They are ordinary notes, each with an id and a document of its own.
- **Inserting a snippet** at the caret (`src/lib/editor/insert-markdown.ts`):
  the command palette's **Insert template into note** and plugin effects.
- **Restoring a version** goes through `applyMarkdown` in `NoteEditor.svelte`,
  which applies only the difference (`minimalDocDiff`) as one transaction.

Rust cannot build a fragment. A save that sends a body without `yrs_state`
writes only the body of a Markdown note that has no state yet, and is refused
with `markdown_state_required` for one that has a state. Nothing outside the
editor edits the text of a Markdown note the editor has opened.

## What reads `body`

None of these open the editor. They all trust `body`:

| Reader                                   | Where                                                                        |
| ---------------------------------------- | ---------------------------------------------------------------------------- |
| Full-text search index                   | `note_search_*` triggers in `src-tauri/storage-core/src/migrations.rs`       |
| Search snippets in the frontend fallback | `src/lib/api/search-matcher.ts`                                              |
| Backlinks and note relations             | `src/lib/notes/note-relations.ts`                                            |
| Outline in the note sidebar              | `src/lib/components/NoteSidebar.svelte`                                      |
| Markdown, document and PDF export        | `src/lib/note-exporters/`, `src/lib/notes-export/index.ts`                   |
| User templates (a template is a note)    | `src/lib/templates/user-templates.ts`, `src/lib/plugins/templates.ts`        |
| Attachment references                    | `register_body_refs` and the sweep in `src-tauri/storage-core/src/assets.rs` |
| Sync upload                              | `push.rs` sends `body` beside `yrs_state` in every note payload              |

## Sync and `body`

A pull merges `yrs_state` and writes `body` from the merged state
(`yrs_doc::markdown_body` in `apply_note_payload`,
`src-tauri/sync-core/src/sync/apply/notes.rs`), whichever device's rendering
came along. Edits two devices made offline both show in search and previews
right after the pull, and a stale body an older app sent with a merged state is
made whole. A rendering alone never queues a push: a body goes up only with an
edit.

When the merged state cannot be rendered (content this app does not know, or a
note no editor has opened), a row with unpushed content keeps its own body and
every other row takes the incoming one. Whether a row with changes to push
really has unpushed content is checked with `yrs_doc::contains_state`, because
another account signing in marks every row for a push
(`sync_items::forget_account`).

A device with `editor.math` or `editor.trimTrailing` off saves another spelling
of the same document. After a merge it holds the default spelling until its
next own save, and sends nothing because of it. An app up to 0.5.1 also trims
inside code blocks, so its `body` can differ there from a newer app's, and
neither sends the difference.

A lagging `body` must never decide that an attachment is unused. Anything that
does also reads the live Yjs content (`yrs_doc::live_strings`), and a remote
delete of an attachment a note still shows is refused (`note_still_drawing` in
`src-tauri/sync-core/src/sync/claim.rs`). Without both, a device pushing an old rendering
can free an image the merged document still shows.

## Content the editor doesn't know

y-prosemirror deletes what the schema can't build. An element with an unknown
node name, and a whole text run with an unknown mark, are deleted from the Yjs
document as soon as the editor binds. An attribute the schema lacks is dropped
on the next edit. All of it syncs to every device. So a newer version that adds
a node, mark or attribute would lose it to every older device that opens the
note.

`src/lib/editor/unknown-content.ts` guards against this, against the live
schema (it includes what Crepe features add, so math is unknown while the math
setting is off):

- Before binding, `NoteEditor` walks the fragment. A note with unknown content
  is never bound: it shows its stored `body` read-only with a banner, and
  nothing is saved, checkpointed, captured to history or sent to the live room
  for it. Sync still stores remote updates, and the shown `body` refreshes when
  one arrives. Reopening it in a version that knows the content edits it as
  usual.
- While bound, `watchUnknownContent` checks every transaction on
  `beforeObserverCalls`, which runs before the binding's observer. On a find it
  unbinds the editor inside that transaction, then switches to the read-only
  state. The document is saved as state without a body, since a body rendered
  here would lack the new content. That keeps typing from before the switch and
  stores what the live room brought.
- Unknown attributes also count. Keeping them through an edit would mean
  patching y-prosemirror's `updateYFragment`, so they make the note read-only
  like the rest.

Nothing else rewrites the fragment. Rust only merges states
(`yrs_doc::merge_remote`), plugin data lives in a column of its own, and a body-only
save of a Markdown note that has a state is refused.

## What makes a blockquote a callout

A callout is a blockquote whose first text is the marker: `[!type]`, an
optional `+` or `-`, then a space or the line end (`CALLOUT_MARKER` in
`src/lib/editor/plugins/prose/callouts.ts`). The note keeps the plain
blockquote; the plugin only draws it. Jannik's rule (2026-12-12):

- Text before the marker makes a plain quote: `> test [!warning]` is not a
  callout, and typing between `>` and `[!type]` turns a callout into one. That
  is intended.
- Text directly after the marker, with no space, makes a plain quote too:
  `> [!tip]X` is not a callout, and its save escapes the bracket
  (`> \[!tip]X`).
- An escaped marker, `> \[!tip] x`, is a callout here. Milkdown's parser drops
  the backslash, so the editor can't tell it from `> [!tip] x`, and a save
  writes it unescaped.
- An empty title, `> [!tip]` alone on its line, shows the type as the title.

While the caret is elsewhere the marker is hidden behind the type's icon, so
the editor keeps the caret from landing next to it by accident:

- A click on a header whose marker was hidden goes into the title: at its left
  edge, after the marker and its space; to the right of the title line, at the
  title's end instead of on the next line.
- In a callout with no title, End on the title line goes to the title.
- In a callout with no title, a character typed right after the marker gets a
  space in front, so it starts the title instead of ending the callout. A `+`
  or `-` typed there becomes the fold sign, if the marker has none yet.

## Other Milkdown instances

These render Markdown without being the note editor. A rework has to keep their
output consistent with it:

- `src/lib/components/history/ReadonlyNoteView.svelte` and
  `MilkdownDiffView.svelte`: read-only Crepe for the version history dialog.
- `src/lib/kanban/description-markdown.ts`: one detached Milkdown editor with
  only the CommonMark preset, turning Kanban card descriptions into HTML.
- `src/lib/onboarding/PracticeEditor.svelte`: the editor in first-run setup.

## Folio notes (experimental)

A Markdown note of `payload_schema` 3 is a Folio note
(`note_schema::FOLIO`). Its `yrs_state` holds Folio's block tree, a `blocks`
map and a `root` array, and no `prosemirror` fragment. It opens in
`FolioNoteEditor.svelte`, which runs the Folio core as Wasm under CodeMirror
(the `folio-codemirror` package). The vault setting `editor.folio` makes new
Markdown notes Folio notes, and the file tree's menu converts one note either
way (`notes::convert`).

- **Layout, not schema, picks the reader.** `markdown_body`, `live_strings`
  and `has_editor_content` look at the state's root types
  (`yrs_doc::folio::is_layout`) and render a Folio state with Folio's own
  export. So the stale-save merge, the pull's body, the asset sweep and
  `bring_shown_assets` need no version passed in.
- **Seeds.** storage-core gives a Folio note its state when it is made or
  converted. A Folio note that arrives without one is seeded by `createFolio`
  from the body, whose bytes follow from the body alone, so devices that seed
  one body merge into one copy. That holds only between devices on the
  same Folio version. A note converted back to the classic editor gets no
  state, and Crepe seeds it from the body as it does an import.
- **One Folio release.** `folio-codemirror` comes from a Folio release's
  tarball and storage-core's three Folio crates from the same tag, so the
  Wasm that edits a note and the crates that seed and render it agree. Bump
  both together. To work against a Folio checkout, point both at it without
  committing: a `link:` to its `packages/folio-codemirror` (build the Wasm
  there with `pnpm build:wasm`) and a
  `[patch."https://github.com/jannikgohr/folio"]` with `path` entries for
  the three crates in `~/.cargo/config.toml`.
- **A save of the wrong layout is refused** with `note_schema_unknown`, the
  same reason as a note of a newer version. An editor that was open during a
  conversion keeps its edit as a conflict copy.
- **The live room** takes the Folio editor as its document: it has the
  `on('update')` and `applyUpdate(update, origin)` of a Y.Doc, so
  `CollabProvider` needs no adapter. Folio also takes the room's awareness,
  writes its caret to the `folio` field and draws the others' from `user`.
  Crepe writes `cursor`, so the two editors don't see each other's carets.
  The awareness needs a Y.Doc of its own for its client id.
- **Shortcuts are the hotkey bus's.** `hostKeys` leaves every Folio key
  that is not plain typing to the host, and `FOLIO_COMMANDS` maps the
  catalogue's ids to Folio's command names. A key Folio would bind itself
  can't be rebound, so a new Folio command gets a catalogue entry. The ones
  a classic note has no action for are in `FOLIO_ONLY_COMMANDS`, and their
  keys pass through there.
- **mindstream draws the surfaces** it has components for: the toolbars
  through `commands`, `FindBar` through `find`, and the `[[` and `@` menus
  through `completion`. The `/` menu, the selection toolbar, the link
  popover, the table menu and the language picker are Folio's own. Note
  links and mentions take the classic editor's classes through
  `host.linkLook`. Folio asks on every draw and keeps no answer, so the
  editor sends `redraw` when the tree, the deleted notes or the user
  change. Folio draws a copy of the missing-note icon, so the icon's
  tooltip is the link's `title` and its click is heard on the pane.
- **The look is a block of variables** at the top of the Folio section in
  `app.css`: font, text size, line height, gaps, heading sizes and marker
  colors, with a second block for phones. Set one on `.folio-note` to change
  it everywhere, history and onboarding included. Folio reads only the block
  below it. Gaps are padding, since CodeMirror does not measure margins. The
  list indent is fixed in Folio.
- **Checkers:** native builds hand `checkSegments` to Folio's `host.check`
  and open `DiagnosticPopover` from `host.diagnosticMenu`. Web builds turn
  on Folio's `spellcheck` feature instead, live with the setting. Folio skips
  the text of `mindstream://` links, as the classic editor does.
- Everything else that makes a Markdown note follows `editor.folio`: tray
  and shortcut notes read it from `content-settings.json`
  (`ui_settings::folio_notes`), and setup's first note carries it. The
  history shows a Folio note's versions in Folio and compares them as
  Markdown text. Demo notes stay classic.
- **Undo does not survive a reload** in a Folio note, by decision: it starts
  with an empty history, as after a quit, and registers no
  `retainUndoOnUnload`. yrs 0.28 keeps part of an undo's record in memory
  only, so a saved history would replay wrong after a reload.
- Older apps (0.5.2 and later) open a Folio note read-only. 0.5.0 and 0.5.1
  cannot sync into a space of format 2, so they never see one.

## What a replacement editor must provide

- A Markdown serializer that runs **without a mounted editor** and gives the
  same output as the editor. Without one, `body` can't be refreshed after a
  merge, and the lag described above stays.
- The same Yjs layout (`prosemirror` fragment, element attributes for node
  attributes such as an image's `src`), or a migration for every stored
  `yrs_state`, every version in history, and every device still on an old app.
- Attachment links as `asset:mindstream/<id>` in one attribute value. The
  sweep's byte pre-check and `live_strings` rely on a link never being split
  across typed characters.
- Seeding from Markdown with a fixed client id, so independently seeded copies
  of one note merge cleanly.
- An answer for body-only writers. Today they may only write notes no editor
  has opened; to edit others they need a way to edit the fragment directly.
