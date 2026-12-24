# Contributing

Thanks for working on Mindstream Notes! This page covers the conventions the
tooling enforces. It's worth a skim before your first commit, since the git
hooks will bounce anything that doesn't follow them.

For everything else:

- **Environment setup** (per-OS prerequisites, builds): [docs/BUILDING.md](docs/BUILDING.md)
- **How the app fits together:** [docs/internal/architecture.md](docs/internal/architecture.md)
- **Design notes, test docs and security notes:** [docs/internal/](docs/internal/README.md)
- **Running the tests:** [e2e-tests/README.md](e2e-tests/README.md)

## Getting started

The commands to install and run the app are in the README's
[Development](README.md#development) section.

## Branches

Branch off `main` and give it a `<type>/<short-description>` name that matches
the change, like `feat/note-pinning`, `fix/trash-restore`, `refactor/sync-scopes`,
or `docs/architecture`. Open pull requests against `main`, and CI needs to be
green before it can merge.

## Commits

We use [Conventional Commits](https://www.conventionalcommits.org), with one
twist that catches most people the first time: the scope is required. The
`commit-msg` hook runs commitlint (its config is
[here](.config/commitlint/commitlint.config.cjs)) and expects:

```
type(scope): subject
```

- **type** is one of `feat`, `fix`, `docs`, `refactor`, `perf`, `test`, `build`,
  `ci`, `chore`, `style`, or `revert`, all lower-case.
- **scope** is required and lower-case. It names the area you touched, such as
  `sync`, `e2e`, `architecture`, or `config`. A bare `docs:` gets rejected;
  `docs(architecture):` is what it wants.
- **subject** is written in the imperative, with no full stop at the end, and the
  whole header stays under 100 characters.

```sh
# good
git commit -m "fix(sync): retry scoped push after a folder re-home"
git commit -m "docs(e2e): split the strategy doc"

# rejected
git commit -m "docs: add overview"        # missing scope
git commit -m "Fix(Sync): Retry."         # capitalised, trailing period
```

The commit body has no line-length limit, so wrap it however reads best.

## What the hooks do

`pnpm install` sets up husky, so these run on their own. If one fails it blocks
the commit; fix the underlying issue rather than skipping the hook.

| Hook           | What it runs                                                                                                                                                                                      |
| -------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **pre-commit** | `lint-staged` (prettier `--check` on staged web/docs files, the theme lint on staged `src/` files, and the translation lint when a bundle or plugin manifest is staged), then `format:rust:check` |
| **commit-msg** | `commitlint` (the rules above)                                                                                                                                                                    |

One thing to know about the pre-commit step: prettier runs in check mode, not
write mode, so it complains about unformatted files instead of fixing them for
you. It's easiest to format first and then stage:

```sh
pnpm format         # prettier (web + docs) plus rustfmt (Rust)
# or just one side:
pnpm format:web
pnpm format:rust
```

## Tests and coverage

No hook runs the tests. CI runs them on pull requests and on pushes to `main`,
so run the pieces your change touches before you push:

```sh
pnpm check          # svelte-check (types + Svelte diagnostics)
pnpm test           # vitest (frontend unit)
cd src-tauri && cargo test   # Rust unit
cd src-tauri && cargo clippy -- -D warnings   # Rust lints, as CI runs them
cd backend/server && cargo test   # sync server, needs Postgres (see its README)
```

On Linux, Rust coverage also tests the native tray menu. Install `xvfb` and
`xauth`, plus `dbus` for `dbus-run-session`. The coverage script starts a virtual
display and session bus when no display is available.

The app's logic layer is held at 80% line coverage on both sides, frontend
through the v8 provider and Rust through `cargo-llvm-cov`. Integration surfaces
(IPC, network sync, native dialogs, editor and canvas code) are left out of that
number and covered by the e2e suites instead. The sync server is measured
differently: its integration tests run the server inside the test process, so
they count, and its floor sits a little under the measured number and goes up as
tests land. CI measures coverage, and you can check it yourself:

```sh
pnpm test:coverage          # frontend, enforces 80%
pnpm test:coverage:rust     # desktop Rust, enforces 80%
pnpm test:coverage:server   # sync server, enforces the floor in its script
```

The sync engine's tests that need a live server are ignored in a plain
`cargo test`. CI runs them against the test stack when a change touches sync,
storage, the server or the client library. To run them yourself, start a server
with open signup and no sign-in limit (`pnpm backend:test:up` gives one on port
18080):

```sh
cd src-tauri && MINDSTREAM_TEST_SERVER_URL=http://127.0.0.1:18080 cargo test -p mindstream-sync-core -- --ignored
```

A pull request that changes a documented sync rule (the sync parts of
[limitations.md](docs/internal/limitations.md),
[server-design.md](docs/internal/server-design.md) or
[sync-and-sharing.md](docs/sync-and-sharing.md)) runs the full sync lab on its
final commit before it merges. CI does not run it. It takes about 35 minutes,
and [e2e-tests/README.md](e2e-tests/README.md) says what it needs:

```sh
pnpm test:sync-lab
```

An optional, ignored test checks the LanguageTool wire format against a real
server; its file header says how to run it:

```sh
MINDSTREAM_LT_ENDPOINT=http://localhost:8010 cargo test --test languagetool_contract -- --ignored --nocapture
```

## Licences

Parts of this repository are under different licences.
[REUSE.toml](REUSE.toml) says which applies to each file, and the texts are in
[LICENSES/](LICENSES). A contribution is made under the licence of the part it
changes:

- MIT OR Apache-2.0 for the app and everything not named below
- AGPL-3.0-only for `backend/server/`
- BSD-3-Clause for `vendor/etebase-rs/`
- MIT for `packages/svelte-kanban/`

The Gradle wrapper in `src-tauri/gen/android/` and the plugin icons from
Lucide and Simple Icons keep their upstream licences too.

The server is a program of its own. The app does not contain it and talks to it
over the network. The files in [`protocol/`](protocol), which both are tested
against, are under the app's licence.

A new file takes the licence of the folder it is in and needs no header. A
file that comes from somewhere else, or a folder under another licence, needs
an entry in `REUSE.toml`, and the text in `LICENSES/` if the licence is new
here. CI runs `reuse lint`, which fails when a file has no answer.

`LICENSES/` and `REUSE.toml` cover the files in this repository. What the
builds carry from others is listed in two generated files:

- [`static/THIRD-PARTY-NOTICES.txt`](static/THIRD-PARTY-NOTICES.txt) for the
  desktop and Android apps, the web app and the demo. Every one of them ships
  it at its root, and Settings → About links it. It names the fonts, data and
  compiled C and Wasm that come with KaTeX, Excalidraw, pdfmake, pdf-lib,
  pica, Typst and SQLite, then every Rust crate and npm package the builds are
  made from, with their licence texts.
- [`backend/server/THIRD-PARTY-NOTICES.txt`](backend/server/THIRD-PARTY-NOTICES.txt)
  for the crates in the server binary. The image carries it in
  `/usr/share/doc/mindstream-server/`.

[`scripts/notices/generate.mjs`](scripts/notices/generate.mjs) writes both.
cargo-about (0.9.3, `cargo install cargo-about --locked --features cli`) lists
the crates, and a production build records the npm packages it bundles. After
a change to `pnpm-lock.yaml` or a `Cargo.lock`, run:

```sh
pnpm build
pnpm notices
```

and commit what changed. CI checks both files against the lockfiles, in the
`js` and `server` jobs and in the release dry run. The check fails when:

- a file no longer matches what the generator writes,
- a crate or package has a licence the generator does not accept or cannot
  read (`ACCEPTED` and `CLARIFIED` in the script; add one only after reading
  the licence),
- pdfmake's prebuilt bundle carries a library that is not installed and has
  no licence file in `scripts/notices/pdfmake-bundle/` (`PREBUILT`), or a crate that
  compiles in C code from another project no longer has that project's licence
  file where `VENDORED` expects it,
- a part that sections 1 and 2 of the app's file describe by hand moved to
  another version (`PINNED`). Read its entry and the licence texts it points
  to again, and update them.

Those sections, and sections A to K with their licence texts, are written by
hand in the file itself: the generator keeps everything above section 3 as it
is and rewrites the rest. Edit them when a build starts to carry a font or
Wasm module from others that it did not.

A part under a licence that asks for its source to be available (GPL, MPL,
LPPL and the like) gets a source line: where the unchanged files of that exact
version can be had. The generator adds it for crates (`SOURCE_OFFERED`); the
hand-written entries carry it as a `Source:` line. Where a licence offers a
choice, the entry names the one used, the most permissive that fits.

Whether a contribution to `backend/server/` from outside needs an agreement
first is not decided yet. See
[the design](docs/internal/server-design.md#licensing-and-layout).

## CI

[`.github/workflows/test.yml`](.github/workflows/test.yml) runs on every push to
`main` and every pull request; its header comment lists the jobs and when each
one runs. What the end-to-end suites cover is in
[docs/internal/e2e/flows.md](docs/internal/e2e/flows.md).

A draft pull request runs only change detection and the formatting check, in
every workflow. Open one as a draft while you work, test locally, and mark it
ready when it is finished and rebased: that runs everything else once. A push
to a ready pull request runs it all again. Each run asks GitHub whether the pull
request is a draft when it starts, because the event can be out of date: a push
and marking ready back to back still get the full run. If you do both, mark it
ready first and push second. The other way round, marking it ready cancels the
run of the push, and that run's cancelled matrix jobs stay on the commit as
failed checks.

Workflows and composite actions reference every action, `actions/*` included,
by full commit SHA with the version in a trailing comment. Dependabot
([`.github/dependabot.yml`](.github/dependabot.yml)) moves them forward in one
grouped pull request a week. Two actions take their tool from the ref, so pin
them differently:

- `dtolnay/rust-toolchain`: a commit on `master` plus a `toolchain:` input. Its
  `stable` and version branches add a commit that is not on `master`, and GitHub
  may garbage-collect it.
- `taiki-e/install-action`: a release commit plus a `tool:` input. A tool-name
  tag such as `@cargo-llvm-cov` moves with every release.
