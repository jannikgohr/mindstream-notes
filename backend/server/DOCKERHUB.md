# Mindstream server

The sync server for [Mindstream Notes](https://github.com/jannikgohr/mindstream-notes),
a local-first, end-to-end encrypted Markdown notes app: accounts, encrypted
storage, sharing and live editing in one process on PostgreSQL. The app
encrypts everything before it leaves the device, so the server stores only
ciphertext. It also hosts the browser app at its own address.

## Tags

- `X.Y.Z`: one release.
- `X.Y`: the newest release of that line.
- `latest`: the newest release.

Each tag covers `linux/amd64` and `linux/arm64`.

## Run it

The image runs under the project's Compose file, next to PostgreSQL. The
[self-hosting quick start](https://github.com/jannikgohr/mindstream-notes/blob/main/docs/self-hosting.md)
walks through it, including HTTPS and connecting the apps. Every setting is in
[Server configuration](https://github.com/jannikgohr/mindstream-notes/blob/main/docs/server-configuration.md).

## License

The server is AGPL-3.0-only, and the browser app it serves is MIT or
Apache-2.0. The licences of the crates and packages they are built from are in
`/usr/share/doc/mindstream-server/THIRD-PARTY-NOTICES.txt` and
`/usr/share/mindstream-server/web/THIRD-PARTY-NOTICES.txt`. Source:
[backend/server](https://github.com/jannikgohr/mindstream-notes/tree/main/backend/server).
