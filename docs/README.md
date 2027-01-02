# Documentation

What the app is and where to get it is in the [README](../README.md).

## Using the app

- [Sync and sharing](sync-and-sharing.md): connecting a vault to a server,
  your recovery key, two-factor sign-in, shared folders and live editing
- [Importing notes](import.md): Markdown folders, Obsidian, Joplin and
  Evernote, and what each becomes
- [Backup and restore](backup-and-restore.md): what a backup holds, and
  restoring versus merging
- [The command line program](command-line.md): running and syncing a vault
  without the app's windows
- [The local API](local-api.md): letting other programs on your computer read
  and write notes, with tokens
- [Giving an AI agent access](ai-agents.md): `mindstream mcp`, and an account
  of its own for an agent
- [Custom themes](custom-themes.md): making your own theme preset
- [Plugins](plugins.md): installing and approving plugins, and the plugins
  that come with the app
- [Known limitations](known-limitations.md): trade-offs and gaps to check
  before you report a bug about sync, history or an import
- [Moving to 0.5](https://github.com/jannikgohr/mindstream-notes/blob/v0.5.0/docs/moving-to-0.5.md): updating from 0.4
  through 0.5.1, with your devices, shared folders and server

## Running a sync server

- [Self-hosting quick start](self-hosting.md): the server with Docker Compose,
  and connecting the app to it
- [Server configuration](server-configuration.md): every setting, proxies,
  limits and what is on disk
- [Server administration](server-administration.md): accounts, signup codes,
  invite links, storage limits, backups and upgrades

## Writing plugins

- [Writing plugins](plugin-development.md): your first plugin, testing,
  debugging and signing
- [Manifest reference](plugin-manifest.md): every field, contribution and
  permission
- [Runtime reference](plugin-api.md): exports, effects, host calls, note
  events, background jobs and limits
- [Views](plugin-views.md): sidebar and tab views
- [Batching host calls](plugin-batch-api.md): the experimental batch interface
- [Examples](../plugin-sdk/examples/README.md): TypeScript versions of two
  core plugins

## Working on the app

- [Building](BUILDING.md): prerequisites, dev and release builds, Android
- [Contributing](../CONTRIBUTING.md): branches, commits, hooks and tests
- [Internal documentation](internal/README.md): architecture, design notes,
  tests and security notes
