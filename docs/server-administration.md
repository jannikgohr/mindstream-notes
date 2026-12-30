# Sync server administration

Running a sync server once it is up. To set one up, follow the
[self-hosting quick start](self-hosting.md). Every setting is in
[Server configuration](server-configuration.md).

Run the commands below from the directory that holds `compose.yml`.
`docker compose exec` runs them inside the server container, with the server's
settings. The account and signup-code commands use the blob directory and
secret key the server made on its first start. They refuse to run, and change
nothing, when they find no blob directory, one without the database's
`database.id`, or no secret key: a run outside the container, or before the
server first started.

## Accounts

```sh
docker compose exec server mindstream-server user list
docker compose exec server mindstream-server user disable <username>
docker compose exec server mindstream-server user enable <username>
docker compose exec server mindstream-server user delete <username>
```

Disabling an account signs out all its devices and keeps its data. It stays a
member of the folders others share with it. Invite links it made stop working
while it is disabled and work again once you enable it. To end them for good,
have an **Admin** of the folder remove the account from it.

Deleting an account removes everything it owns on the server, and can't be
undone. That includes the folders it shared, for everyone they are shared with.

The server holds no password or key, so it can't reset a password. Someone who
forgot theirs sets a new one with their recovery key, under **Forgot your
password?** in the app.

## Signing up

`MINDSTREAM_SIGNUP` sets who may create an account.

| Value    | Who can sign up                                                         |
| -------- | ----------------------------------------------------------------------- |
| `closed` | Someone you gave a signup code                                          |
| `invite` | That, and someone holding an invite link that was made to allow signups |
| `open`   | Anyone who can reach the server                                         |

You can't create an account for someone, because the account's keys are made on
their own device. Give them a signup code instead:

```sh
docker compose exec server mindstream-server signup-code create --note "for Ann"
docker compose exec server mindstream-server signup-code list
docker compose exec server mindstream-server signup-code revoke <id>
```

The code is printed once. It works for one signup within 7 days, or within
`--days`, up to 365. The note is for you, and the person signing up never sees
it.

With `invite`, anyone with **Admin** access to a shared folder can make an
invite link that also lets its holder create an account. Choose it when the
people on your server should be able to bring in others without asking you.

## Invite links

An invite link is an address on this server, `/join/<id>#<secret>`. Opened in
a browser, it shows a page with an **Open in Mindstream Notes** button, an
**Open in the web app** button when the server hosts the browser app, and how
to paste the link into the app. Route `/join/` through your reverse proxy along
with `/api/`, or the page is missing.

## Account security

An account can require a code from an authenticator app at sign-in. Any app
that does standard TOTP codes works, such as Aegis, Bitwarden or Google
Authenticator. Setting it up gives the user ten single-use backup codes.

The server has to read the authenticator secrets back to check a code. It
seals them under a key kept outside the database. Give the key as
`MINDSTREAM_SECRET_KEY`, 32 bytes as URL-safe base64:

```sh
openssl rand -base64 32 | tr '+/' '-_'
```

The server refuses to start with a key in any other form, such as a hex
string.

Or leave it unset and the server creates one on first start, in
`/data/blobs/secret.key` under Compose. To see it:

```sh
docker compose exec server cat /data/blobs/secret.key
```

Back the key up. Without it, every authenticator set up so far stops working,
and each of those accounts needs the reset below. Someone holding the key and
the database can make valid codes, though they still need a password to use
one. A created key sits in the blobs volume, so a volume backup holds both. To
keep the key out of the volume, set `MINDSTREAM_SECRET_KEY` before the first
start, and back up `.env` apart from the volumes. Changing the key later stops
every authenticator set up under the old one.

Someone who has lost their authenticator and their backup codes, and has no
device still signed in, needs you:

```sh
docker compose exec server mindstream-server user reset-2fa <username>
```

Signing in then takes the password alone. Make sure the person asking owns the
account before you run it.

A device that has not synced for `MINDSTREAM_SESSION_IDLE_DAYS`, 90 by default,
is signed out, so a lost device does not stay signed in for ever.

## Limits

An account has no limits until you give it some:

```sh
docker compose exec server mindstream-server user limit <username> \
  --plan basic --storage-mib 1024 --max-spaces 10 --max-members 5 --max-item-mib 50
docker compose exec server mindstream-server user usage <username>
docker compose exec server mindstream-server user unlimit <username>
```

A limit you leave out does not apply, and each `user limit` replaces all the
account's limits. `--plan` is a name the user sees, `custom` if you leave it
out.

On the server, each vault that syncs to an account and each folder the account
shares is a collection. `--max-spaces` limits how many collections the account
owns. `--max-members` limits the people in one collection, the owner included.
`--max-item-mib` limits one note or attachment. `--read-only` stops the account
from storing anything new.

Storage counts everything in the account's collections, whoever wrote it: the
content, and the keys, names and references that come with it. The server
can't tell a note from an attachment, so there is no limit on the number of
notes. Someone joining a shared folder adds their copy of its key, so they
can't accept an invitation to a folder whose owner is out of room.

At a limit, the server refuses what would add to it with status 402 and one of
these codes: `storage_full`, `item_too_large`, `space_limit`, `member_limit`,
or `plan_lapsed` for an account set to `--read-only`. It always accepts
deletions, and it never removes anything to bring an account back under a
limit. The app keeps what was refused on the device, shows a notification that
names the limit, and sends it once there is room.

The server keeps each item's current revision and the
`MINDSTREAM_KEEP_REVISIONS` before it. A deleted item keeps only the record that
it was deleted. What the server drops stops counting towards storage at once.

### From another program

A billing system can set the same limits over HTTP. Set
`MINDSTREAM_ADMIN_TOKEN` and send it as a bearer token. Without the variable the
routes don't exist. To try the routes from the server's directory, load the
token from `.env` into the shell first:

```sh
export "$(grep '^MINDSTREAM_ADMIN_TOKEN=' .env)"
curl -X PUT http://localhost:3735/admin/v1/account/<username>/entitlements/ \
  -H "Authorization: Bearer $MINDSTREAM_ADMIN_TOKEN" -H "Content-Type: application/json" \
  -d '{"plan":"basic","storageLimitBytes":1073741824,"maxSpaces":10,
       "maxMembersPerSpace":5,"maxItemBytes":52428800,"readOnly":false}'
curl http://localhost:3735/admin/v1/account/<username>/ \
  -H "Authorization: Bearer $MINDSTREAM_ADMIN_TOKEN"
curl -X DELETE http://localhost:3735/admin/v1/account/<username>/entitlements/ \
  -H "Authorization: Bearer $MINDSTREAM_ADMIN_TOKEN"
```

A field left out of the body is a limit that does not apply, and a missing
`plan` leaves the plan name empty. The interface sets
limits and reads usage and nothing else. It can't reach anything an account
stores. Keep it off the internet all the same, by not routing `/admin/` through
the reverse proxy.

Make the token long and random, for example with `openssl rand -base64 32`.
Admin requests count against the sign-in limit of the address they come from,
and nothing else slows down guessing. With `MINDSTREAM_AUTH_RATE_PER_MINUTE=0`,
the token's length is all that protects it. Keep it where the billing system
reads it and in `.env`, nowhere else.

## Backups

The server's data is in two Compose volumes, `postgres` and `blobs`. Docker
prefixes their names with the directory, so in a directory called `mindstream`
they are `mindstream_postgres` and `mindstream_blobs`.

- `postgres` holds the accounts, the encrypted items and the small chunks.
- `blobs` holds the larger chunks, the authenticator secret key unless you set
  `MINDSTREAM_SECRET_KEY`, and the id that ties it to the database, see
  [Blob directory](#blob-directory).

Back up both from the same moment. With the server stopped, this writes
`mindstream.dump` and `blobs.tar.gz` into the current directory:

```sh
docker compose stop server
docker compose exec -T postgres pg_dump -U mindstream -Fc mindstream > mindstream.dump
docker compose run --rm --no-deps -T --entrypoint tar server cz -C /data . > blobs.tar.gz
docker compose start server
```

Keep a copy of `.env` with them, for your settings and `MINDSTREAM_SECRET_KEY`
if you set it.

To restore, start from empty volumes, on a new host or after
`docker compose down -v`, with `compose.yml` and the saved `.env` in place:

```sh
docker compose up -d --wait postgres
docker compose exec -T postgres pg_restore -U mindstream -d mindstream < mindstream.dump
docker compose exec -T postgres psql -U mindstream -d mindstream -c \
  "UPDATE change_counter SET value = greatest(value, (extract(epoch FROM now()) * 1000000)::bigint)"
docker compose run --rm --no-deps -T --entrypoint tar server xz -C /data < blobs.tar.gz
docker compose up -d
```

The `psql` line raises the number the server gives each change. The apps ask for
changes above the last number they have seen. Without the line they would miss
what is written after the restore, until the restored server has counted up to
that number. Run it before the server starts, each time you restore. If you
bring the volumes back another way, for example from a snapshot of the host,
stop the server if it came up by itself, run the line with only `postgres`
running, then start the server.

Notes written after the backup stay on the devices that have them. The restored
server does not get them by itself. When somebody changes such a note, that
device can't send anything any more. Its sync stops with "the server does not
have it". This can happen after a restore from any backup that is older than the
last sync of a device. To get the device going again:

1. Make a new note and copy the text into it, without the pictures. Save those
   to files. If the folder of the note is newer than the backup too, make a new
   folder for the new note.
2. Delete the old note for good. Moving it to the trash is not enough. Do the
   same on the other devices, which still have the old note.
3. Sync, then add the pictures to the new note.

If you have copied the pictures along with the text, the sync goes on stopping.
Delete the new note for good as well and start again.

## Stopping and restarting

On `docker stop`, or SIGTERM or Ctrl+C without Docker, the server takes no new
connections and closes live editing and the change feed. Requests already under
way get eight seconds to finish. The server is gone within ten seconds, the time
`docker stop` gives it by default, so a compose file needs no
`stop_grace_period`. Don't set one below ten seconds.

A request that takes longer ends without an answer, or with a `502` from your
reverse proxy. An upload cut off like that is stored whole or not at all, and the
app sends it again with its next sync. Apps reconnect by themselves once the
server is back.

## Upgrading

The steps are in the
[quick start](self-hosting.md#4-operations-and-backups): back up, fetch the
current `compose.yml`, then `docker compose pull` and `docker compose up -d`.

A server run from a clone of the repository, in `backend/server`, keeps its
data in the volumes `server_postgres` and `server_blobs`. Keep running it from
there, and run `git pull` before the two commands. A server built from the
repository, as its [README](../backend/server/README.md) describes, upgrades
with `git pull` and then
`docker compose -f compose.yml -f compose.build.yml up -d --build`. That builds
the browser app along with the server and takes several minutes.

Changes that need you to act before an upgrade are listed here, newest first.

**Coming from a server older than 0.5.0.** This release starts a new
[data generation](#data-generations). It refuses to start on the old database
and changes nothing in it. Nothing migrates the old data. The new server needs
an empty database and an empty blob directory. With Compose, remove both
volumes as [Data generations](#data-generations) shows, not only
`mindstream_postgres`, or the server refuses the old blobs, see
[Blob directory](#blob-directory).

Accounts, shared folders, invite links and signup codes don't carry over. The
notes come from the apps. 0.5 imports each device's notes on its first start,
and uploads them once its user has created their account again. With
`MINDSTREAM_SIGNUP` at `closed` or `invite`, make a signup code for each person
on the new server before they sign up.

Apps and server must both run 0.5 to sync. A 0.4 app can't sign in, create an
account or sync with the new server, and a 0.5 app stops syncing with the old
one. Either way the notes wait on each device, so you can update the server
before or after the apps.
[Moving to 0.5](https://github.com/jannikgohr/mindstream-notes/blob/v0.5.0/docs/moving-to-0.5.md#updating-a-household-or-team) tells your users
what to do, and in which order.

To go back, set `MINDSTREAM_IMAGE` to the version you ran before, and restore
the backup you made before the upgrade, as [Backups](#backups) shows. Apps have
to be back on 0.4 to use it.

## Data generations

The database records which generation of server data it holds. A release that
can't use an older server's data, or whose data an older server can't use,
starts a new generation. 0.5.0 starts generation 2. Releases before it are
generation 1.

Before the server or one of its commands changes anything, it compares the
database's generation with its own:

- An empty database gets this release's tables and generation.
- The same generation starts as usual.
- An older generation is refused with a message and a non-zero exit. Nothing
  is changed.
- A newer generation is refused the same way. Update the server.

To keep using the old data, go back to the server version you ran before. The
database is as it left it.

To start over, point the server at an empty database and an empty blob
directory. With Compose, back up both volumes first if you may want to go back,
then:

```sh
docker compose down -v
docker compose up -d
```

`down -v` deletes both of the stack's volumes.

Without Compose, set `MINDSTREAM_DATABASE_URL` to a new database and
`MINDSTREAM_BLOB_DIR` to a new directory. Keep the old database and blob
directory together to go back, or remove both.

## Blob directory

A blob directory belongs to one database. The server deletes blobs that its
database does not use, so started on the wrong database it would delete them
all. On the first start it writes an id into `database.id` in the blob
directory and into the database, and every start compares the two.

The server and its commands refuse to start, change nothing, and name the blob
directory and the database, when:

- the database is new and the directory holds blobs. This is a 0.4 server's
  directory, or one whose database was removed or replaced, for example by
  removing only the `mindstream_postgres` volume.
- the directory's `database.id` doesn't match the database, or the database is
  new and the directory already has a `database.id`, even with no blobs. Another
  server may still use that directory. Remove `database.id` only if no server
  uses the directory any more, for example after a first start that stopped
  before it finished. Otherwise use a new directory.
- the database has an id, and the directory holds blobs but no `database.id`.
  If the directory does belong to that database, for example when it was
  restored without the file, write the id the message names into the file.

To get going, point `MINDSTREAM_BLOB_DIR` at an empty directory to start
without that data. Or point the server at the database the directory was used
with, restored from a backup if need be. The server's start gives an empty
directory without `database.id` the database's id; the account and signup-code
commands never do.

## What the server does not protect against

- The server hands the browser app its code on every load. Whoever controls the
  server or its reverse proxy can change that code, and changed code can read
  everything the browser app holds. The installed app loads no code from the
  server. `MINDSTREAM_WEB_APP=false` serves no browser app.
- Signing in does not reveal whether a username exists, but signing up on a
  server with open signup does. Any signed-in account can look up others by
  name to invite them, at 30 names a minute and 20 names a day that turn out
  to be nobody's, by default. Usernames appear in sharing dialogs anyway.
- A removed member keeps the encrypted data they already synced. The server
  stops sending them anything new, but can't take back what they have.
- The server holds back password guessing per address, 10 attempts a minute by
  default, and per account, 10 wrong passwords in 10 minutes. A botnet that
  spreads a few guesses per address per account stays under both. A long
  password and two-factor sign-in stop it.
