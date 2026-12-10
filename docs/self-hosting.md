# Self-hosting quick start

This guide sets up the Mindstream Notes sync server with Docker Compose. The
server holds accounts and encrypted notes, and handles sharing and live
editing. It also hosts the browser app. Open the server's HTTPS address in a
browser and Mindstream Notes runs there, signed in to that server.

You need a Linux host with Docker Engine and the Docker Compose plugin
(`docker compose`). Every setting is in
[Server configuration](server-configuration.md), and day-to-day tasks are in
[Server administration](server-administration.md).

## 1. Install the server

The server runs from the published image
[`jannikgohr/mindstream-server`](https://hub.docker.com/r/jannikgohr/mindstream-server),
for amd64 and arm64. Download the Compose file and its settings into a
directory of their own:

```sh
mkdir mindstream && cd mindstream
curl -fLO https://raw.githubusercontent.com/jannikgohr/mindstream-notes/main/backend/server/compose.yml
curl -fL -o .env https://raw.githubusercontent.com/jannikgohr/mindstream-notes/main/backend/server/.env.example
```

Generate a database password:

```sh
openssl rand -hex 32
```

Paste it into `POSTGRES_PASSWORD` in `.env`. The stack does not start without
it. Set it before the first start. Changing it later does not change the
database's password. Leave the other settings as they are for now. Signup
starts closed, so nobody can create an account without a signup code from you.

`MINDSTREAM_IMAGE` in `.env` picks the release. Change the tag after the
colon: `jannikgohr/mindstream-server:latest` follows the newest release, `:0.5`
follows 0.5 patch releases, and `:0.5.1` stays on that release until you change
it.

Start the stack and check that the server answers. The first start pulls the
images:

```sh
docker compose up -d
curl -f http://127.0.0.1:3735/healthz
curl http://127.0.0.1:3735/api/v1/mindstream/info/
```

The first `curl` prints `ok`. The second shows the server's version and signup
policy.

The server log (`docker compose logs server`) starts with a warning about
`X-Forwarded-For`. Under Docker it appears at every start. It matters once you
set `MINDSTREAM_BIND` to anything but `127.0.0.1`. See
[Trusted proxies](server-configuration.md#trusted-proxies).

## 2. Choose how devices connect

The server listens only on the host's loopback address so far. Choose one of
the options below. After any change to `.env`, run `docker compose up -d` in
the directory that holds `compose.yml`.

### Option A: IP address over HTTP (trusted networks only)

For a first test, or a home network you trust, without a reverse proxy. Don't
use plain HTTP over the internet.

In `.env`:

```dotenv
MINDSTREAM_BIND=0.0.0.0
MINDSTREAM_TRUSTED_PROXIES=127.0.0.1/32
```

The second line stops the server from believing `X-Forwarded-For` from the
devices that connect to it.

Docker routes published ports past `ufw`, so a `ufw` rule on the host does not
protect port 3735. Filter it on your router or a network firewall, or set
`MINDSTREAM_BIND` to the host's LAN address instead of `0.0.0.0`. Never forward
the port from your router to the internet.

Opening `http://192.168.1.50:3735/healthz` from another device on the network,
with your server's LAN address, should show `ok`. In the app, enter the server
URL the same way, with `http://` and the port: `http://192.168.1.50:3735`.

The app accepts `http://` only for local addresses:

- `localhost` and names ending in `.localhost`, `.local` or `.lan`
- loopback, private and link-local IPv4 (`127.x`, `10.x`, `172.16.x` to
  `172.31.x`, `192.168.x`, `169.254.x`) and Tailscale's `100.64.0.0/10`
- IPv6 `::1`, `fc00::/7` and `fe80::/10`, and IPv4-mapped forms of the above

Any other address needs `https://`, so use option B.

The browser app does not run at a plain-HTTP address. Browsers give it the
storage it needs only over HTTPS or on `localhost`. Use option B or C for it,
or open `http://localhost:3735` on the server itself.

### Option B: Domain over HTTPS (an existing reverse proxy)

For a reverse proxy you already run that handles HTTPS certificates, such as
Caddy, nginx or Traefik.

Point your domain, for example `notes.example.com`, at the proxy. Have the proxy
forward everything except `/admin/` to the server over HTTP/1.1, with WebSocket
upgrades, `/` and the browser app included.
[Reverse proxy](server-configuration.md#reverse-proxy) lists what else the proxy
has to pass on, including request bodies up to 75 MiB, and has an nginx
example.

If the proxy runs on the same host, keep `MINDSTREAM_BIND=127.0.0.1` and forward
to `http://127.0.0.1:3735`.

If the proxy runs on another host, set `MINDSTREAM_BIND=0.0.0.0` or the host's
private address, and forward to `http://<server-address>:3735`. Firewall port
3735 so that only the proxy can connect, in front of the host as in option A.
Set `MINDSTREAM_TRUSTED_PROXIES` to the proxy's address. Never trust a network
with strangers on it just to make forwarding work.

On a server the internet can reach, also set every name devices use for it,
comma separated:

```dotenv
MINDSTREAM_PUBLIC_HOSTS=notes.example.com
```

Sign-in through any name not on the list then fails with an error that starts
`This login was made for`.
[Host names](server-configuration.md#host-names) explains why the setting
matters.

Test from anywhere:

```sh
curl -f https://notes.example.com/healthz
```

In the installed app, enter `https://notes.example.com` as the server URL,
without `/api/`. Open the same address in a browser for the browser app.

### Option C: Tailscale Serve (private HTTPS, no public ports)

For HTTPS between the devices on your tailnet, without a domain or a reverse
proxy. Install [Tailscale](https://tailscale.com/download) and sign in on the
server and on every device that will sync. Turn on MagicDNS and HTTPS
certificates for your tailnet.

Keep `MINDSTREAM_BIND=127.0.0.1`, and run Tailscale Serve on the Docker host:

```sh
sudo tailscale serve --bg --https=443 3735
tailscale serve status
```

On Linux, changing the Serve configuration needs root, unless you once made
your user the operator with `sudo tailscale set --operator=$USER`.

Tailscale prints an address like `https://your-server.your-tailnet.ts.net`.
Enter it as the server URL in the app, or open it in a browser for the browser
app, on any device in your tailnet. With `--bg`, Serve keeps running in the
background and after a reboot. To stop it:

```sh
sudo tailscale serve --https=443 off
```

Serve reaches only your tailnet. It forwards every path, `/admin/` included, so
leave `MINDSTREAM_ADMIN_TOKEN` unset. See the
[Tailscale Serve documentation](https://tailscale.com/docs/features/tailscale-serve)
for access control.

## 3. Create an account and connect the app

Create a signup code for yourself:

```sh
docker compose exec server mindstream-server signup-code create --note "First account"
```

The code is shown only once. It works for one signup within seven days.

Install the
[Mindstream Notes app](https://github.com/jannikgohr/mindstream-notes/releases),
version 0.5.0 or later. Older apps can't sign in to this server.

1. During setup choose **Your own server**, or later choose **Self-hosted** in
   **Settings → Account & Sync → Server**.
2. Enter the server URL from your option and choose **Check URL**.
3. Choose **Create an account**. Enter a username, an email address, the
   password twice and the signup code, then choose **Create account**.
4. The app shows your recovery key once. Store it somewhere safe before you
   continue. Without it, a forgotten password locks you out for good.
5. Create a note and choose **Sync now**.

Your other devices sign in with the same server URL, username and password.
The browser app needs no URL. Choose **Self-hosted** there and sign in.

To let other people in, see
[Signing up](server-administration.md#signing-up). What the app does once it is
connected is in [Sync and sharing](sync-and-sharing.md).

## 4. Operations and backups

Run these from the directory that holds `compose.yml`:

```sh
docker compose ps
docker compose logs --tail=100 server
docker compose exec server mindstream-server user list
```

Back up both Docker volumes from the same moment, and keep a copy of `.env`.
[Backups](server-administration.md#backups) has the commands.

To upgrade, read the [upgrade notes](server-administration.md#upgrading) and
make a backup. Fetch the current `compose.yml` with the same `curl -fLO` line as
in step 1. `.env` stays as it is. If `MINDSTREAM_IMAGE` names a version, change
it. Then:

```sh
docker compose pull
docker compose up -d
```

A server that can't use the data it finds exits without changing it, see
[Data generations](server-administration.md#data-generations).

Docker names the volumes after the directory that holds `compose.yml`, so the
same file in another directory starts with empty volumes. Keep running the
server from the same directory.

`docker compose down -v` deletes both volumes and every note on the server.
Don't run it unless that is what you want.
