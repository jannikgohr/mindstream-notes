# Releasing

[`.github/workflows/release.yml`](../../.github/workflows/release.yml) runs on a
pushed `v*.*.*` tag. It builds every platform into a draft GitHub release and
writes `latest.json`, the manifest the in-app updater reads from the latest
published release. The draft's text comes from `docs/releases/vX.Y.Z.md`, and
it carries the server's `compose.yml` and `.env.example`, the latter as
`env.example` because GitHub renames asset names that start with a dot. The
[self-hosting guide](../self-hosting.md#1-install-the-server) downloads both
from the latest release by those names. Try the bundles, then publish the
draft. From that moment AppImage, Windows and macOS apps offer to install the
update, and .deb, .rpm and sideloaded Android apps send users to the release
page. Apps installed from Google Play get it only from the Play listing.

Every other run of the workflow is a dry run: it checks `compatibility.json` and
the release notes, builds and signs every bundle as a tag would, with a
throwaway updater key and Android keystore, and publishes nothing. The bundles
stay on the run as artifacts for three days. Pull requests
that change the workflow, `tauri.conf.json`, the Android project or the
compatibility check run it, so do Dependabot's action bumps, and it runs weekly
on `main` and by hand from the Actions tab. A dry run checks the version
`package.json` names, so it fails at the compatibility check after a break lands
and before the version bump names the breaking release.
[`pages.yml`](../../.github/workflows/pages.yml) does the same for the web demo:
pull requests that change the demo and a weekly run build and test it, and only
a published release or a manual run deploys it.

## Checklist

1. Set the version in `package.json`, `src-tauri/tauri.conf.json`,
   `src-tauri/Cargo.toml` and `backend/server/Cargo.toml`, and let both
   `Cargo.lock` files follow (`cargo update --workspace` in `src-tauri` and in
   `backend/server`). Commit it as `chore(version): release X.Y.Z`. The server
   reports its version at `/api/v1/mindstream/info/`, and apps show it when the
   protocols differ.

   In the same commit, write the release notes in `docs/releases/vX.Y.Z.md`
   without a title: GitHub shows the tag as one. The first paragraph sums up
   the release, and `latest.json` carries it as `notes`. The workflow stops
   before it builds anything when the file is missing.

2. Decide whether the release is breaking, as described below. If it is, update
   `compatibility.json` in the same pull request as the change that breaks. If
   it is not, leave the file alone.
3. Before tagging, check that the last dry run of the Release workflow on
   `main` passed, or start one from the Actions tab. Run the packaged app suite
   with the shipped build profile, which CI never builds (see
   [build performance](build-performance.md)):
   `MINDSTREAM_E2E_PRODUCTION_PROFILE=1 pnpm test:e2e:app`.
4. Tag the commit `vX.Y.Z` and push the tag.
5. A macOS job that ends cancelled with no steps never got a runner. Rerun the
   failed jobs (`gh run rerun <run> --failed`): they add to the same draft, and
   `latest.json` is written once every desktop job has passed.
   When the workflow is done, install the bundles, check the update from the
   previous release, read the draft and publish it. Fix a mistake in the notes
   on `main` as well as in the draft, so the repository keeps what was
   published.
6. Publishing starts
   [`server-image.yml`](../../.github/workflows/server-image.yml), which
   pushes the server image to Docker Hub as `X.Y.Z` and `X.Y`, and as
   `latest` when GitHub marks the release latest, and then sets the Docker Hub
   overview from `backend/server/DOCKERHUB.md`. Check that it passed. Without
   the `DOCKERHUB_OVERVIEW_TOKEN` secret it skips the overview with a warning.

## Breaking releases

[`compatibility.json`](../../compatibility.json) names in `last_breaking` the
newest release whose data or server older apps cannot use, and in
`upgrade_notes` a page that tells users what changes. The release workflow
copies both into `latest.json`. An app older than `last_breaking` warns in its
update notification and its update prompt, and the prompt links the notes. An
app at or above it asks as usual. Only apps from 0.5.0 on read these keys: 0.4.x
ignores them and offers 0.5.0 with its usual prompt.

Every release repeats the value instead of flagging itself, because users skip
releases. A user on 0.5.0 who is offered 0.6.1 must still be warned when 0.6.0
broke something, and 0.6.1's manifest is the only one their app reads.

A release is breaking when an app from before it can no longer use what the new
one leaves behind:

- The protocol level rises: `PROTOCOL_LEVEL` in `backend/server/src/lib.rs` and
  `SUPPORTED_PROTOCOL` in `src-tauri/sync-core/src/server.rs`. Older apps stop
  syncing with an updated server.
- The local database lineage changes: `APPLICATION_ID` in
  `src-tauri/storage-core/src/migrations.rs`. The new app refuses the old
  database file and the old app refuses the new one.
- Anything else that leaves older apps unable to read the data, such as a new
  baseline schema that replaces the migration list.

These are not breaking:

- An appended migration. Only a downgraded app meets the newer schema, and the
  updater never downgrades.
- A raised `SPACE_FORMAT`. The app upgrades its spaces itself, and an older app
  pauses the raised space and tells the user to update. An owner's app raises
  every space the account owns, so once one device of an account has synced
  with the new app, the account's older devices pause on its vault and on
  the folders it shares. A shared folder follows its owner's app: while the
  owner has an older one, a member with the new app keeps its changes to the
  folder on the device until the owner updates.
- A new version of a note kind (`payload_schema`). From 0.5.2 on, an app
  opens a note of a version it does not know read-only, refuses to write its
  content in the database, and keeps its own unsent edits as a conflict copy
  when a pull brings another version. 0.5.2 raised `SPACE_FORMAT` to 2 to keep
  0.5.0 and 0.5.1, which do none of that, away from such notes.
- A new server data generation on its own (`DATA_GENERATION`). It stops a server
  downgrade, and apps only notice it when the protocol level moves too.
- A new node, mark or attribute in the Markdown editor's schema. From 0.5.0 on,
  an app opens a note holding content its schema lacks read-only and never
  writes it, so the older app leaves the new content alone. See
  [the Markdown editor](markdown-editor.md#content-the-editor-doesnt-know).
  Apps older than 0.5.0 delete such content on open, and the deletion syncs:
  reaching them safely would take a raised `SPACE_FORMAT`.
- An optional field in a sync payload or an item's metadata, or a new item
  type, within the rules under [Formats](server-design.md#formats). From 0.5.0
  on, an app keeps the fields it does not know and writes them back unchanged,
  and passes items of a type it does not know over without a warning.

For a breaking release, edit `compatibility.json`:

1. Set `last_breaking` to the version of the release, such as `"0.6.0"`.
2. Write upgrade notes for users, like [Moving to 0.5](https://github.com/jannikgohr/mindstream-notes/blob/v0.5.0/docs/moving-to-0.5.md), and
   set `upgrade_notes` to their link at the release tag:
   `https://github.com/jannikgohr/mindstream-notes/blob/v0.6.0/docs/...`. The
   tag link keeps working after `main` moves on.
3. Set `markers` to the new values.

Later releases leave the file alone. Never set `last_breaking` to a release that
breaks nothing, and never delete the file: an app that is still older than the
break needs every later manifest to warn it.

## What enforces it

- Tests pin each breaking marker to `markers`:
  `src-tauri/src/compatibility_tests.rs` and
  `backend/server/tests/compatibility.rs`. Changing a marker fails CI until
  `compatibility.json` changes with it.
- The first job of the release workflow runs
  [`scripts/release-compatibility.sh`](../../scripts/release-compatibility.sh)
  before anything is built. It fails when the file is missing or malformed,
  when `last_breaking` is newer than the release or older than at the previous
  release tag, and when `markers` changed since that tag while `last_breaking`
  does not name the release being made.
  `scripts/release-compatibility.sh v0.5.0` prints the keys it would add to
  `latest.json`.
- An app that finds no `last_breaking`, or one it cannot read, updates without a
  warning. A broken manifest never blocks an update.
