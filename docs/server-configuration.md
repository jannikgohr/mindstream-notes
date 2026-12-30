# Sync server configuration

Every setting of the sync server, and how it behaves behind a proxy. To set a
server up, follow the [self-hosting quick start](self-hosting.md). Accounts,
signup codes, limits and upgrades are in
[Server administration](server-administration.md).

## Where settings go

Under Docker Compose, settings go in `.env` next to `compose.yml`. The server
reads them as `MINDSTREAM_*` variables, or as command-line flags named after
them, so `MINDSTREAM_SIGNUP` is `--signup`.

A variable in `.env` reaches the server only if `compose.yml` passes it on. The
**Compose** column says which ones it does. A setting marked _no_ has no effect
in `.env`. To change one of those, put it in a `compose.override.yml` next to
`compose.yml`, which Compose reads on its own and which survives fetching a new
`compose.yml`:

```yaml
services:
  server:
    environment:
      MINDSTREAM_MAX_BODY_BYTES: '104857600'
```

Compose reads the override only when you name no files with `-f`. With
`compose.build.yml`, add `-f compose.override.yml` as well.

| Variable                                              | Default           | Compose                  | Meaning                                                                                      |
| ----------------------------------------------------- | ----------------- | ------------------------ | -------------------------------------------------------------------------------------------- |
| `MINDSTREAM_DATABASE_URL`                             | required          | from `POSTGRES_PASSWORD` | Postgres connection string                                                                   |
| `MINDSTREAM_DATABASE_CONNECTIONS`                     | 16                | _no_                     | Connections kept open to Postgres                                                            |
| `MINDSTREAM_LISTEN`                                   | 0.0.0.0:3735      | set by the image         | Address to listen on                                                                         |
| `MINDSTREAM_BLOB_DIR`                                 | data/blobs        | set by the image         | Where large chunks are stored, see [What is on disk](#what-is-on-disk)                       |
| `MINDSTREAM_SIGNUP`                                   | closed            | yes                      | Who may sign up: `closed`, `invite` or `open`. See [Signing up][signup]                      |
| `MINDSTREAM_PUBLIC_HOSTS`                             | empty             | yes                      | Names devices use for the server, comma separated. See [Host names](#host-names)             |
| `MINDSTREAM_TRUSTED_PROXIES`                          | loopback only     | yes                      | Networks whose `X-Forwarded-For` is believed. See [Trusted proxies](#trusted-proxies)        |
| `MINDSTREAM_AUTH_RATE_PER_MINUTE`                     | 10                | yes                      | Sign-in attempts per address per minute. 0 turns the limit off                               |
| `MINDSTREAM_AUTH_RATE_BURST`                          | 20                | _no_                     | Attempts an address may make at once before the rate applies                                 |
| `MINDSTREAM_LOOKUP_RATE_PER_MINUTE`                   | 30                | yes                      | Lookups of another account by name, per account per minute. 0 turns the limit off            |
| `MINDSTREAM_LOOKUP_RATE_BURST`                        | 30                | _no_                     | Lookups an account may make at once before the rate applies                                  |
| `MINDSTREAM_UNKNOWN_NAMES_PER_DAY`                    | 20                | yes                      | Names an account may look up per day that turn out to be nobody's. 0 turns the limit off     |
| `MINDSTREAM_MAX_CONNECTIONS_PER_ADDRESS`              | 128               | yes                      | Connections, and separately sockets, one address may hold open. 0 turns the cap off          |
| `MINDSTREAM_MAX_CONNECTIONS`                          | 10000             | yes                      | The same for the whole server. 0 leaves only the limit on open files                         |
| `MINDSTREAM_ADMIN_TOKEN`                              | unset             | yes                      | Turns on the [interface for setting account limits][admin-api]                               |
| `MINDSTREAM_SECRET_KEY`                               | unset             | yes                      | Key that seals authenticator secrets. See [Account security][security]                       |
| `MINDSTREAM_SECRET_KEY_FILE`                          | see below         | _no_                     | Where the server creates that key when none is given                                         |
| `MINDSTREAM_TOTP_ISSUER`                              | Mindstream Notes  | _no_                     | Name an authenticator app shows for accounts here                                            |
| `MINDSTREAM_APP_URL`                                  | the releases page | yes                      | Where the invite link page sends people without the app                                      |
| `MINDSTREAM_MAX_PAGE_BYTES`                           | 33554432          | _no_                     | Most content one response carries. See [Response size](#response-size)                       |
| `MINDSTREAM_KEEP_REVISIONS`                           | 10                | yes                      | Earlier revisions kept per item besides the current one. They count towards storage          |
| `MINDSTREAM_SESSION_IDLE_DAYS`                        | 90                | yes                      | Days a device may go without syncing before the server signs it out. 0 never does            |
| `MINDSTREAM_MAX_BODY_BYTES`                           | 78643200          | _no_                     | Largest request body accepted                                                                |
| `MINDSTREAM_MAX_BODY_BYTES_IN_FLIGHT`                 | 1073741824        | yes                      | Bytes of request bodies held in memory at once. See [Request size](#request-size)            |
| `MINDSTREAM_MAX_BODY_BYTES_IN_FLIGHT_PER_ADDRESS`     | 268435456         | yes                      | The same for one address. Keep it above `MINDSTREAM_MAX_BODY_BYTES`                          |
| `MINDSTREAM_MAX_RESPONSE_BYTES_IN_FLIGHT`             | 536870912         | yes                      | Bytes of responses held in memory at once. See [Response size](#response-size)               |
| `MINDSTREAM_MAX_RESPONSE_BYTES_IN_FLIGHT_PER_ADDRESS` | 134217728         | yes                      | The same for one address                                                                     |
| `MINDSTREAM_INLINE_CHUNK_BYTES`                       | 20480             | _no_                     | Chunks up to this size stay in the database                                                  |
| `MINDSTREAM_WEB_APP`                                  | true              | yes                      | Serve the browser app at `/`. `false` serves none. See [Browser app](#browser-app)           |
| `MINDSTREAM_WEB_DIR`                                  | unset             | set by the image         | The browser app's files. Unset serves no app                                                 |
| `MINDSTREAM_TEST_RESET`                               | false             | yes                      | For development only. Leave it `false`. Under Compose, `true` stops the server from starting |

[signup]: server-administration.md#signing-up
[admin-api]: server-administration.md#from-another-program
[security]: server-administration.md#account-security

Compose reads these from `.env` for itself:

| Variable               | Default                               | Meaning                                                                                                    |
| ---------------------- | ------------------------------------- | ---------------------------------------------------------------------------------------------------------- |
| `POSTGRES_PASSWORD`    | required                              | The database password. Compose builds `MINDSTREAM_DATABASE_URL` from it                                    |
| `MINDSTREAM_IMAGE`     | `jannikgohr/mindstream-server:latest` | The server image. In place of `latest`, `0.5` follows 0.5 patch releases and `0.5.1` stays on that release |
| `MINDSTREAM_PORT`      | 3735                                  | The host port the server is published on                                                                   |
| `MINDSTREAM_BIND`      | 127.0.0.1                             | The host address that port is published on. See [Trusted proxies](#trusted-proxies)                        |
| `MINDSTREAM_CPU_LIMIT` | 0.0                                   | CPU cap in cores. 0.0 leaves it uncapped. Docker refuses a cap above the host's CPU count                  |

The server's memory limit is 4 GiB, set under `deploy: resources: limits:` in
`compose.yml`. Change it in `compose.override.yml`, together with the limits
under [Response size](#response-size).

Log levels come from `RUST_LOG`, by default
`mindstream_server=info,tower_http=warn`. Compose does not pass it on, so set it
under `environment:` in `compose.override.yml`.

`GET /healthz` answers `ok` while the server is up. The app's **Check URL**
button calls it. `GET /api/v1/mindstream/info/` returns the server's version,
protocol level and signup policy as JSON.

## Host names

A device signs each sign-in for the host name it connects to, and the server
refuses a sign-in made for another name. With `MINDSTREAM_PUBLIC_HOSTS` empty,
the server compares that name with the request's `Host` header, which the
sender chooses. A server that someone tricked a user into signing in to can
then pass that sign-in on to yours, with your name as the `Host`, and get a
session for the account.

Set `MINDSTREAM_PUBLIC_HOSTS` on a server the internet can reach, to every name
devices use for it. A sign-in through any other name then fails with an error
that starts `This login was made for`. With the setting empty, that error behind
a proxy means the `Host` header reaching the server is missing or differs from
the name the device used.

## Trusted proxies

The sign-in limit and the connection caps count per client address. Behind a
proxy, that address comes from `X-Forwarded-For`, which the server believes
only from trusted networks. Whoever connects from a trusted network can pick the
address they are counted under, so never trust a network with strangers on it.

`MINDSTREAM_TRUSTED_PROXIES` takes networks, comma separated. Unset, it trusts
loopback alone. Set, it trusts exactly the networks it lists. The server
refuses to listen on anything but loopback while the variable is unset. Set it
to the networks of the proxies you run, loopback included if one of them is on
the same machine, or to `127.0.0.1/32` for none.

Under Docker, a connection to a published port can reach the server from the
Docker network's gateway, a private address. So when `.env` leaves the
variable empty, `compose.yml` trusts loopback and the private ranges
`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16` and `fc00::/7`. Narrow it when
you set `MINDSTREAM_BIND` to anything but `127.0.0.1`. The server logs a warning
about it at every start under Compose.

Docker publishes ports past `ufw`, see
[option A of the quick start](self-hosting.md#option-a-ip-address-over-http-trusted-networks-only).

## Connection limits

An address may hold `MINDSTREAM_MAX_CONNECTIONS_PER_ADDRESS` connections open,
and as many sockets. A socket is an open note or a device's change feed. An
IPv6 address counts with its whole /64. A trusted proxy is not held to the
connection cap, but the sockets it forwards count per client. Clients behind a
NAT, or behind a proxy that sends no `X-Forwarded-For`, share one allowance.
Raise the cap or set it to 0 for them.

`MINDSTREAM_MAX_CONNECTIONS` counts every connection, a trusted proxy's
included. Each connection is an open file, so the server raises its limit on
open files as far as the system allows and keeps the total under it. If it
warns at startup that the limit leaves room for fewer connections than
configured, raise the limit. Under Compose, set `ulimits: nofile:` for the
`server` service in `compose.override.yml`. Running the binary, use `ulimit -n`,
or `LimitNOFILE` under systemd.

The server closes a connection on which nothing has moved for two minutes,
unless it is still working on the request it got there. It
pings open sockets every 30 seconds, so a live socket never goes quiet, and
nginx's default 60-second read timeout does not cut one off.

### Timeouts

The server cuts off slow clients. A request head has to arrive within 30
seconds. A body has to arrive at about 1 KiB a second, and a response has to be
taken at about 16 KiB a second, and neither may take more than about half an
hour.

## Response size

One response carries at most `MINDSTREAM_MAX_PAGE_BYTES` of content. The app
pages through anything larger by itself. An item too large for one page goes
out alone, but it still has to fit the limits below.

The server holds a response in memory until the client has taken it, and
encoding one takes about as much again.
`MINDSTREAM_MAX_RESPONSE_BYTES_IN_FLIGHT` caps what the server holds at once,
and `MINDSTREAM_MAX_RESPONSE_BYTES_IN_FLIGHT_PER_ADDRESS` what one address may
hold of that. Past either, the server answers `503` and the app tries again
later. Responses of 64 KiB or less don't count, so the health check and small
syncs keep working when the room is full. The server raises either setting to
`MINDSTREAM_MAX_PAGE_BYTES` plus 1 MiB if it is lower, so a full page always
fits.

To size the memory limit, add twice `MINDSTREAM_MAX_BODY_BYTES_IN_FLIGHT` and
twice `MINDSTREAM_MAX_RESPONSE_BYTES_IN_FLIGHT`, and keep the sum under the
limit. With the defaults that is 3 GiB of the 4 GiB in `compose.yml`.

## Request size

The server holds a request body in memory until the request is done, and
decoding it takes about as much again. `MINDSTREAM_MAX_BODY_BYTES` is the
largest one body may be. A larger one is answered `413`, and so is one past a
reverse proxy's upload limit. The app then sends the same changes in smaller
requests, halving them until they go through. A single note or attachment
larger than the limit stays on the device, and a notice says it is too large
for the server and names the proxy's upload limit as the likely cause, see
[Reverse proxy](#reverse-proxy).
`MINDSTREAM_MAX_BODY_BYTES_IN_FLIGHT` caps what the server holds at once, and
`MINDSTREAM_MAX_BODY_BYTES_IN_FLIGHT_PER_ADDRESS` what one address may hold of
that. Past either, the server answers `503` and the app
tries again later. Everyone behind a proxy that is not in
`MINDSTREAM_TRUSTED_PROXIES` counts as one address. Signing in and signing up
take 64 KiB at most, whatever these say.

## Reverse proxy

The server speaks plain HTTP/1.1. TLS, HTTP/2 and public headers are the
reverse proxy's job. The proxy has to:

- pass the original `Host` header through while `MINDSTREAM_PUBLIC_HOSTS` is
  empty, see [Host names](#host-names)
- send `X-Forwarded-For`
- pass WebSocket upgrades under `/api/`, which live editing and the change feed
  use
- allow request bodies up to `MINDSTREAM_MAX_BODY_BYTES`, 75 MiB by default, or
  large attachments fail to upload. nginx allows 1 MiB unless told otherwise.
- route everything except `/admin/`, which stays off the public internet. A
  proxy that routes only `/api/`, `/join/` and `/healthz` serves no browser app.

A minimal nginx front:

```nginx
map $http_upgrade $connection_upgrade {
    default upgrade;
    ''      close;
}

server {
    listen 443 ssl;
    server_name notes.example.com;
    ssl_certificate     /etc/ssl/notes.example.com/fullchain.pem;
    ssl_certificate_key /etc/ssl/notes.example.com/privkey.pem;
    add_header Strict-Transport-Security "max-age=63072000; includeSubDomains" always;

    # MINDSTREAM_MAX_BODY_BYTES
    client_max_body_size 75m;

    location / {
        proxy_pass http://127.0.0.1:3735;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;
    }
    location /admin/ {
        return 404;
    }
}
server {
    listen 80;
    server_name notes.example.com;
    return 301 https://$host$request_uri;
}
```

## Browser app

The image carries the browser app, built from the same source as the server,
and the server serves it at `/`. The app keeps its notes in the browser and
signs in to this server only. It syncs, shares folders and edits live like the
installed app, with two gaps. Everything under **Settings → Account & Sync →
Security** needs the installed app: two-factor sign-in, the recovery key, the
password and the device list. So does recovering items that sync set aside
because it could not read them.

`MINDSTREAM_WEB_APP=false` serves no browser app. The server answers no
cross-origin requests, so a browser app hosted elsewhere can't sync with it.

Files under `/_app/immutable/` may be cached for a year. Everything
else is sent as `no-cache`. A cache or CDN in front has to respect that.

The image keeps a brotli and a gzip copy of each of the app's text and Wasm
files over 1 KiB, and the server sends one to a browser that accepts it, so the
reverse proxy does not need to compress the app.

After an upgrade, an open tab fetches the new version in the background. It
switches on a later load, or by itself once the tab is hidden and nothing is
pending, so the first reload may still show the old version.

To run the binary without Docker, point `MINDSTREAM_WEB_DIR` at the output of
`pnpm build:browser` (`.output/build`) from the same checkout. The server
refuses to start when that directory has no `index.html`. That build has no
compressed copies, so the server sends it uncompressed unless the reverse proxy
compresses it.

## What is on disk

Chunks larger than `MINDSTREAM_INLINE_CHUNK_BYTES` are files under
`MINDSTREAM_BLOB_DIR`, one file per chunk. The directory's `database.id` ties
it to its database, see
[Blob directory](server-administration.md#blob-directory).

`MINDSTREAM_SECRET_KEY_FILE` defaults to `secret.key` in the blob directory.
Under Compose the blob directory is `/data/blobs` in the `blobs` volume. What to
back up is in [Backups](server-administration.md#backups).
