# Agent instructions

Read [CONTRIBUTING.md](CONTRIBUTING.md) for branches, commits, hooks and tests.

## Releases and compatibility

Releases go through [docs/internal/releasing.md](docs/internal/releasing.md).
Follow it when you prepare a release or bump the version.

[`compatibility.json`](compatibility.json) tells installed apps, through the
updater manifest, that an update leaves older apps unable to use their data or
server. Users skip releases, so the warning only works if nobody skips the file:

- When a change raises the protocol level, changes the database
  `application_id`, or otherwise leaves older apps unable to read the data, set
  `last_breaking` to the version that ships it, point `upgrade_notes` at notes
  for that release, and update `markers`, in the same pull request.
- An appended migration or a raised `SPACE_FORMAT` is not a break.
- A new node, mark or attribute in the Markdown editor is not a break either:
  from 0.5.0 on, an app opens a note with content its schema lacks read-only
  (see `src/lib/editor/unknown-content.ts`). Keep that guard working.
- Nor is an optional field on a payload or item metadata, or a new item type,
  when it meets the rules in `docs/internal/server-design.md#formats`: from
  0.5.0 on, an app carries fields it does not know back unchanged and passes
  items of a type it does not know over.
- Releases that break nothing leave the file as it is. Never move
  `last_breaking` to a release that breaks nothing, and never delete the file.

A failing compatibility test means a pinned marker moved, and every pinned
marker is a break. Update `last_breaking` and `upgrade_notes` along with
`markers`, not only the number.
