# Self-hosting quick start

Mindstream Notes is a local-first app. This guide deploys its **sync server**
(accounts, encrypted storage, sharing and live editing). The server also hosts
the browser app at its own address, so opening that address in a browser opens
Mindstream Notes. The browser app signs in to that server, syncs, shares
folders and edits live like the installed app. The account's **Security**
settings, such as two-factor setup and the device list, need the installed app.
To serve no browser app, see
[Browser app](server-configuration.md#browser-app). The supplied Docker
Compose stack runs the server and PostgreSQL together.

You need Docker Engine and the Docker Compose plugin (`docker compose`).
Commands below assume a Linux host and a shell.

Every setting is listed in [Server configuration](server-configuration.md), and
day-to-day tasks are in [Server administration](server-administration.md).

## 1. Install the server

The server runs from the published image
[`jannikgohr/mindstream-server`](https://hub.docker.com/r/jannikgohr/mindstream-server),
for amd64 and arm64. It needs two files, the Compose file and its settings.
Download both into a directory of their own:

```sh
mkdir mindstream && cd mindstream
curl -fLO https://raw.githubusercontent.com/jannikgohr/mindstream-notes/main/backend/server/compose.yml
curl -fL -o .env https://raw.githubusercontent.com/jannikgohr/mindstream-notes/main/backend/server/.env.example
```

Generate a strong database password:

```sh
openssl rand -hex 32
```

Edit `.env` and paste the generated password into `POSTGRES_PASSWORD`. The
stack does not start without it. For a private server, leave the signup policy closed:

```dotenv
POSTGRES_PASSWORD=replace-with-generated-password
MINDSTREAM_SIGNUP=closed
MINDSTREAM_PORT=3735
MINDSTREAM_BIND=127.0.0.1
```

These lines show the values to edit; **keep the other settings** from the
downloaded file. Choose an access method below before sharing the server with
other devices.

`MINDSTREAM_IMAGE` in `.env` names the image. `latest` is the newest release;
a version such as `0.5.1` stays on that release until you change it.

Start the stack. The first start pulls the image:

```sh
docker compose up -d
docker compose ps
curl -f http://127.0.0.1:3735/healthz
```

The last command should succeed. You can also inspect the server information:

```sh
curl http://127.0.0.1:3735/api/v1/mindstream/info/
```

The server log (`docker compose logs server`) starts with a warning that
`X-Forwarded-For` is believed from the configured networks. Under Docker it
always does. It reminds you to narrow `MINDSTREAM_TRUSTED_PROXIES` once you know
where your proxy connects from; see
[Trusted proxies](server-configuration.md#trusted-proxies).

## 2. Choose how devices connect

**Choose one** of the following. If you change `.env`, apply the change with
`docker compose up -d` from the directory that holds `compose.yml`.

### Option A: IP address over HTTP (trusted networks only)

Use this for initial testing or for a trusted LAN without a reverse proxy.
Plain HTTP is **not recommended over the public internet**.

In `.env`:

```dotenv
MINDSTREAM_BIND=0.0.0.0
MINDSTREAM_PORT=3735
MINDSTREAM_TRUSTED_PROXIES=127.0.0.1/32
```

The last setting avoids trusting `X-Forwarded-For` headers from direct clients.
Restrict TCP port 3735 to the devices or private network that should connect;
do not forward it from your router to the internet. Docker routes published
ports past `ufw`, so a `ufw` rule on the server does not restrict this port.
Filter in front of the server instead (your router or a network firewall), or
bind to your server's specific LAN IP instead of `0.0.0.0`.

Apply the setting:

```sh
docker compose up -d
```

From another device on that network, open:

```text
http://192.168.1.50:3735/api/v1/mindstream/info/
```

Replace `192.168.1.50` with the server's actual LAN IP. In the app, use
`http://192.168.1.50:3735` as the server URL, including `http://`.

The browser app does not run at this address. Browsers give a page the storage
it needs only over HTTPS or on `localhost`, so use option B or C for it, or
open `http://localhost:3735` on the server itself.

The app accepts `http://` only for local addresses:

- `localhost` and names ending in `.localhost`, `.local` or `.lan`
- loopback, private and link-local IPv4 (`127.x`, `10.x`, `172.16.x` to
  `172.31.x`, `192.168.x`, `169.254.x`) and Tailscale-style `100.64.0.0/10`
- IPv6 `::1`, `fc00::/7` and `fe80::/10`, and IPv4-mapped forms of the above

Any other name or a public address needs `https://`, so use option B for those.

### Option B: Domain over HTTPS (an existing reverse proxy)

Use this if you already run a reverse proxy (for example, Caddy, nginx, Traefik,
or an integrated proxy manager) that handles HTTPS certificates.

Point your domain (for example, `notes.example.com`) at the reverse proxy and
have it forward everything except `/admin/` to the server over HTTP/1.1, with
WebSocket upgrades. Everything includes `/`, where the browser app is.
[Reverse proxy](server-configuration.md#reverse-proxy) lists what else the proxy
has to pass on, including bodies up to 75 MiB, and has a complete nginx example.

**Proxy on the same host:** Keep `MINDSTREAM_BIND=127.0.0.1` and forward to
`http://127.0.0.1:3735`.

**Proxy on another host:** Set `MINDSTREAM_BIND=0.0.0.0` (or bind to an
appropriate reachable private interface), run `docker compose up -d`, and
forward to `http://<mindstream-host-ip>:3735`. **Firewall port 3735 so that only
your reverse proxy can connect**, in front of the server as in Option A.
Configure `MINDSTREAM_TRUSTED_PROXIES` for the
proxy sources that the backend actually sees; Docker's published-port
networking can make that source appear as its bridge gateway. Do not trust
broad, untrusted networks merely to make forwarding work.

Test:

```sh
curl -f https://notes.example.com/healthz
curl https://notes.example.com/api/v1/mindstream/info/
```

Open `https://notes.example.com` in a browser for the browser app. In the
installed app, use `https://notes.example.com` as the server URL (not `/api/`).

On a server the internet can reach, set the names devices use for it in `.env`,
comma separated, and run `docker compose up -d`:

```dotenv
MINDSTREAM_PUBLIC_HOSTS=notes.example.com
```

A device signs each sign-in for the host it believes it talks to. Without this
setting the server compares that host with the request's `Host` header, which
the sender chooses. Someone who tricks a user into signing in to their own
server could relay that sign-in to yours under their server's name and get a
session for the account. Once the setting is set, sign-in through any other
name fails with `wrong_host`, so list every name devices use. The same error
with the setting empty means the `Host` header reaching the server is missing
or differs from the name the device used.

### Option C: Tailscale Serve (private HTTPS, no public ports)

Use this when you want HTTPS between devices on your Tailscale network, without
a public domain or traditional reverse proxy. Install and sign in to
[Tailscale](https://tailscale.com/download) on the server and on every device
that will sync.
Make sure your tailnet has MagicDNS and HTTPS certificates enabled.

Keep the backend published only on loopback:

```dotenv
MINDSTREAM_BIND=127.0.0.1
MINDSTREAM_PORT=3735
```

Run Tailscale Serve **on the same host as Docker**. On Linux, changing the Serve
configuration needs root, unless you made your user the Tailscale operator once
with `sudo tailscale set --operator=$USER`:

```sh
sudo tailscale serve --bg --https=443 3735
tailscale serve status
```

Tailscale prints an HTTPS address like
`https://your-server.your-tailnet.ts.net`. Use that exact URL in the Mindstream
app on another device connected to your tailnet, or open it in a browser there
for the browser app. With `--bg`, Serve keeps
running in the background and resumes after a reboot. To stop sharing:

```sh
sudo tailscale serve --https=443 off
```

Tailscale **Serve** is accessible to your tailnet, not the public internet;
**Funnel** is a different, public feature. Serve forwards the whole service, so
keep `MINDSTREAM_ADMIN_TOKEN` unset unless you separately protect
administrative routes.

See the
[Tailscale Serve documentation](https://tailscale.com/docs/features/tailscale-serve)
for setup and access-control details.

## 3. Create an account and connect the app

With `MINDSTREAM_SIGNUP=closed`, create a one-time signup code:

```sh
docker compose exec server mindstream-server signup-code create --note "First account"
```

Copy the printed code immediately; it is shown only once and expires after
seven days by default.

Install the
[Mindstream Notes app](https://github.com/jannikgohr/mindstream-notes/releases),
version 0.5.0 or later. Older apps can't sign in to this server.
During setup or under **Settings → Account & Sync**, select **Self-hosted**,
enter the base URL for your chosen option, and use **Check URL**. Choose
**Create an account**, enter a username, an email address, a password twice and
the signup code, and confirm with **Create account**. Creating the keys takes a
few seconds. The app then shows your recovery key once; store it safely before
you continue. Then create a note and test **Sync now**. Your other devices sign
in with the same URL, username and password.

The browser app at your server's HTTPS address works the same way, without the
URL: choose **Self-hosted** and sign in or create the account there.

To let more people in, or to make signup by invite link possible, see
[Signing up](server-administration.md#signing-up). What the app offers once
it is connected, from two-factor sign-in to shared folders, is in
[Sync and sharing](sync-and-sharing.md).

## 4. Operations and backups

Useful commands from the directory that holds `compose.yml`:

```sh
docker compose ps
docker compose logs --tail=100 server
docker compose exec server mindstream-server user list
```

**Back up both** Docker volumes, `mindstream_postgres` and `mindstream_blobs`
when the directory is called `mindstream`, and keep a copy of `.env`: one volume without the other is not enough. See
[Backups](server-administration.md#backups).

To upgrade, first make and verify a backup, then:

```sh
cd ~/mindstream
docker compose pull
docker compose up -d
```

The example `~/mindstream` assumes that is where you put `compose.yml`. With a
version in `MINDSTREAM_IMAGE`, change it to the new one before
`docker compose pull`.

A server set up from a clone of the repository keeps its data in volumes
named after `backend/server`. Keep running it from there, with `git pull`
before the two commands: the same `compose.yml` in another directory starts
with empty volumes.

Review the [upgrade notes](server-administration.md#upgrading) before upgrading.
A server that cannot use the data it finds says so and exits without changing
it; see [Data generations](server-administration.md#data-generations).
**Do not run `docker compose down -v`** unless you intentionally want to delete
persistent data.
