# Importer performance

How the importer scales to large vaults, and how to run the big-vault test.
What users see, from the formats to the link matching, is in
[Importing notes](../import.md).

The code lives in [`src-tauri/storage-core/src/import/`](../../src-tauri/storage-core/src/import.rs);
the dialog is
[`ImportNotesDialog.svelte`](../../src/lib/components/ImportNotesDialog.svelte).

## Two phases

The first phase walks the source without reading any note bodies and gives
every note its final id. The second reads one note at a time and rewrites its
links against that complete list. Because every id exists before any body is
rewritten, notes that link to each other work on the first pass, with no
ordering constraint, and a cycle of any length is not a special case.

## Built for a million notes

- A run holds one batch of notes, up to 4 MiB of note files read ahead, and
  the link index. Only the link index grows with the vault: a few entries per
  note, held for the whole run.
- Notes are written in batches of 500, or fewer once a batch holds 64 MiB of
  attachments, so memory stays bounded.
- Natively the whole import is one transaction on a connection of its own
  (`run_import` in `src-tauri/src/import/mod.rs`). A cancel, a failure or a
  crash leaves none of it. The app keeps reading the vault as it was, and the
  frontend holds its writes until the import ends
  (`src/lib/storage/import-activity.svelte.ts`).
- Notes are written directly rather than through the normal note-creation path,
  which does two extra database round trips per note.
- The run happens off the UI thread and reports progress as it goes.

After the import finishes the file tree reloads, which reads every note summary
into the frontend. At a million notes that reload, not the import, is the slow
part.

## Search indexing

The search index (`note_search`, FTS5 with the trigram tokenizer) is most of
an import's work. Each batch drops the `note_search_settle` trigger, which
indexes a note when the next one is marked, writes its notes, indexes them with
their tags in one `INSERT … SELECT`, and recreates the trigger from its own SQL
in `sqlite_schema`. All of that is inside the batch's transaction, so a
rollback or a crash puts the trigger back too. `index_after` in
`search.rs` does it, and a backup merge uses it too.

Through the triggers the same import took almost four times as long:

- FTS5 writes its pending index to disk whenever a statement opens a
  savepoint. Inside a transaction every statement that fires a trigger
  opens one, so each note and each tag flushed a tiny segment. Flushing and
  merging those segments took over half the run.
- Until migration 12, a tag added after its note updated the FTS row, and FTS5
  updates a row by deleting and re-adding all of its tokens, body included.

A larger FTS5 `hashsize` made the bulk insert slower (21 s at the default
1 MiB, 30 s at 16 MiB, 57 s at 64 MiB), and it would persist in the table's
config, so it stays at the default.

## Reading files in the browser

A `FileReaderSync` read costs about a millisecond per file on the test VM
however small the file, and the importer reads each note twice: its
frontmatter during the index, its body during the conversion. Reading a group
of files as one `Blob` costs about a third of that per file, while async reads
were barely faster than synchronous ones. `ImportFiles::read_ahead` lets a
reader return the files after the one asked for. The browser's reader groups
up to 64 files or 4 MiB. A `.jex` archive reads the stretch that holds the
group in one go when it is 4 MiB or less, which depends on the order Joplin
wrote the archive in. The app reads a folder one file at a time.

## Where the time goes

The 20,000-note Wikipedia vault on dev-vm-ubuntu, 2026-11-29, while other
sessions kept the load at 7–12, so the numbers are noisy.

| Host                        | Before |   After |
| --------------------------- | -----: | ------: |
| Browser build, OPFS         |  183 s | 70–81 s |
| Native, desktop import path |  140 s | 36–39 s |

The browser worker after both changes, from a CDP trace of a 70 s import:
35 s in Wasm, most of it the search index; 20 s reading the picked files; 11 s
writing OPFS; 2 s reading it. Progress messages cost milliseconds.

Natively, where `perf` sees inside SQLite: three quarters of the run is the
per-batch search insert, about a third merging FTS5 segments and a quarter
tokenizing trigrams. Writing the notes and their tags is a tenth. The
`COMMIT` then checkpoints a WAL the size of the database, 518 MB, which took
3–11 s.

Left alone:

- `temp_store = MEMORY` on the native import connection keeps statement
  journals in memory, as the Wasm build already does. That would save about
  2.7 GB of temp-file writes and 5–10 % of CPU, but a statement journal holds
  the original of every page its statement changes, and an FTS5 merge in a
  large vault can change a lot of them.
- Reading, parsing and rewriting links take under a tenth of the native run.

## Profiling an import

- Browser: start a CDP `Tracing.start` on the page session with
  `disabled-by-default-v8.cpu_profiler`. The trace then carries the storage
  worker's profile chunks. Time worker cost from the trace, not from
  `bench:vault`'s per-request timings, which include main-thread blocking.
  The shipped Wasm is stripped; for function names, build with
  `CARGO_PROFILE_RELEASE_STRIP=false pnpm build:wasm`. The glue changes too,
  so copy all of `static/browser-wasm/` into
  `.output/svelte-kit/output/client/browser-wasm/`, which is what
  `vite preview` serves, not `.output/build/`.
- Native: `bench:vault --native` drives WebView2 and runs on Windows only.
  Elsewhere, time `run_import_in_one_transaction` on a file database opened
  as `Db::open` opens it, with `perf record -g` on a build with frame
  pointers (`RUSTFLAGS=-Cforce-frame-pointers=yes` and
  `CFLAGS=-fno-omit-frame-pointer` for the bundled SQLite). DWARF unwinding
  loses the callers inside SQLite.

## The Wikipedia performance vault

`pnpm bench:vault` imports a vault built from Simple English Wikipedia into the
browser build and times the import and the file-tree reload. How to run it is in
the [e2e README](../../e2e-tests/README.md).
