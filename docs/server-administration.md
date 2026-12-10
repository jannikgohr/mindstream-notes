# Sync server administration

Running a sync server once it is up: accounts, who may sign up, account
security, storage limits, backups and upgrades. To set one up, follow the
[self-hosting quick start](self-hosting.md). Every setting is listed in
[Server configuration](server-configuration.md).

Run the commands below from the directory that holds `compose.yml`. `docker compose exec`
runs the binary inside the server container, where its settings are. The
account and signup-code commands bring the database schema up to date, open
`MINDSTREAM_BLOB_DIR` and load the secret key, creating the blob directory and
the key when they are missing. Run outside the container with only the database
address, they use the wrong blob directory, and `user delete` leaves the
account's files on disk.

## Accounts

```sh
docker compose exec server mindstream-server user list
docker compose exec server mindstream-server user disable <username>
docker compose exec server mindstream-server user enable <username>
docker compose exec server mindstream-server user delete <username>
```

Disabling an account ends its sessions and keeps its data, including its place
in folders others share with it and any invite links it made. Those links stop
working and start again if the account is enabled, so to end them for good, have
an admin of the folder remove the account from it. Deleting one removes
everything it owns on the server, shared folders included, for everyone they
are shared with too. The server never holds a
password or a key, so it cannot reset a password.

## Signing up

`MINDSTREAM_SIGNUP` says who may create an account.

| Value    | Who can sign up                                                         |
| -------- | ----------------------------------------------------------------------- |
| `closed` | Someone you gave a signup code                                          |
| `invite` | That, and someone holding an invite link that was made to allow signups |
| `open`   | Anyone who can reach the server                                         |

You cannot create an account for someone, because an account's keys are made on
that person's own device. A signup code is how you let one person in:

```sh
docker compose exec server mindstream-server signup-code create --note "for Ann"
docker compose exec server mindstream-server signup-code list
docker compose exec server mindstream-server signup-code revoke <id>
```

The code is printed once. It is good for one signup within a week, or within
`--days` of your choosing.

With `invite`, anyone with **Admin** access to a shared folder can make a link
that also lets its
holder sign up. Choose it when the people on your server should be able to
bring in others without asking you.

## Invite links

A shared folder can be shared by link as well as by username. A link is an address on
this server, `/join/<id>#<secret>`. Browsers keep the part after the `#` to
themselves, so the server never sees the secret and cannot open what the link
carries.

Opened in a browser, a link shows a page with an **Open in Mindstream Notes**
button, an **Open in the web app** button when this server hosts the browser
app, and how to paste the link in by hand.
Route `/join/` through your reverse proxy along with `/api/`, or that page will
be missing.

## Account security

An account can require a code from an authenticator app when signing in. The
codes are standard TOTP, so Google Authenticator, Bitwarden, Aegis and the rest
all work. Setting it up returns ten single-use backup codes.

The authenticator secrets are the one thing the server stores that it can read
back, because checking a code takes the secret itself. They are sealed under a
key that is kept outside the database. Give it as `MINDSTREAM_SECRET_KEY`, 32
bytes as URL-safe base64, or let the server create one on first start; see
[What is on disk](server-configuration.md#what-is-on-disk) for where. To make
one yourself:

```sh
openssl rand -base64 32 | tr '+/' '-_'
```

The server refuses to start with a key in any other form, a hex string
included.

Back that key up. Without it every authenticator set up so far stops working and
each of those accounts needs the reset below. Keep its backup apart from the
database's if you can. Someone holding both can make valid codes, though they
still need a password to use one.

Someone who has lost the authenticator and the backup codes, and has no device
still signed in, needs you:

```sh
docker compose exec server mindstream-server user reset-2fa <username>
```

Signing in then takes the password alone. Be sure the person asking owns the
account before you run it.

A session that no device has used for `MINDSTREAM_SESSION_IDLE_DAYS` ends by
itself, so a device that was put away or lost does not stay signed in for ever.
A device that is running syncs, and that counts as use.

## Limits

An account has no limits until it is given some:

```sh
docker compose exec server mindstream-server user limit <username> \
  --plan basic --storage-mib 1024 --max-spaces 10 --max-members 5 --max-item-mib 50
docker compose exec server mindstream-server user usage <username>
docker compose exec server mindstream-server user unlimit <username>
```

On the server, each vault that syncs to an account and each folder the account
shares is a collection, and `--max-spaces` limits how many the account may
own. A collection counts against its owner, whoever writes into it, and
`--max-members` counts the people in one, the owner included. Once a limit is
reached the server refuses what would add to it with status 402 and a code that
says which limit: `storage_full`, `item_too_large`, `space_limit`,
`member_limit`, or `plan_lapsed` for an account set to `--read-only`. Deletions
are always accepted, and nothing is ever removed to bring an account back under
a limit.

Storage counts everything a collection holds, whoever wrote it: content, and the
keys, names and references that come with it. Someone joining adds their copy of
the keys to it, so a person accepting an invitation to a full or lapsed
account's folder gets the same refusal.

The server can only limit what it can count. It cannot tell a note from an
attachment, so there is no limit on the number of notes.

The app keeps what was refused on the device and sends it once there is room.
Until then it shows a notice that names the limit, and in a shared folder the
owner whose plan it is.

An item keeps its current revision and the `MINDSTREAM_KEEP_REVISIONS` before
it, and a deleted item keeps only the record that it was deleted. What goes
stops counting against the owner straight away.

### From another program

A billing system sets the same limits over HTTP. Set `MINDSTREAM_ADMIN_TOKEN`
and send it as a bearer token; without the variable the routes do not exist.

```sh
curl -X PUT http://localhost:3735/admin/v1/account/<username>/entitlements/ \
  -H "Authorization: Bearer $MINDSTREAM_ADMIN_TOKEN" -H "Content-Type: application/json" \
  -d '{"plan":"basic","storageLimitBytes":1073741824,"maxSpaces":10,
       "maxMembersPerSpace":5,"maxItemBytes":52428800,"readOnly":false}'
curl http://localhost:3735/admin/v1/account/<username>/ \
  -H "Authorization: Bearer $MINDSTREAM_ADMIN_TOKEN"
curl -X DELETE http://localhost:3735/admin/v1/account/<username>/entitlements/ \
  -H "Authorization: Bearer $MINDSTREAM_ADMIN_TOKEN"
```

A field left out of the body is a limit not applied. This interface can set
limits and read usage, and nothing else: it cannot reach anything an account
stores. Keep it off the public internet all the same, by not routing `/admin/`
through the reverse proxy.

`MINDSTREAM_ADMIN_TOKEN` should be long and random (32 bytes from a generator,
base64-encoded). Requests to the admin interface count against the sign-in limit
of the address they come from, and nothing else slows down guessing, so with
`MINDSTREAM_AUTH_RATE_PER_MINUTE=0` the token's length is all that protects it.
Keep a copy where the billing system reads it, and nowhere else.

The app reads the signed-in account's usage from `GET /api/v1/mindstream/usage/`.

## Backups

A server's data is in two compose volumes, and each is useless without the
other. Docker prefixes their names with the folder, so in a directory
called `mindstream` they are `mindstream_postgres` and `mindstream_blobs`.

- `postgres` holds the accounts, the encrypted items, and the chunks up to
  `MINDSTREAM_INLINE_CHUNK_BYTES`.
- `blobs` holds chunks larger than `MINDSTREAM_INLINE_CHUNK_BYTES`, the
  authenticator secret key unless you gave one as `MINDSTREAM_SECRET_KEY`, and
  the id that ties it to the database (see [Blob directory](#blob-directory)).

Take both at the same moment, for example with the server stopped
(`docker compose stop server`, then `docker compose start server`). Keep a copy
of `.env` too, and of the secret key if you set it there. See
[Account security](#account-security) for why the key matters.

## Upgrading

The steps are in the
[quick start](self-hosting.md#4-operations-and-backups): back up, then
`docker compose pull` and `docker compose up -d`. A server you build yourself
(see the [server's README](../backend/server/README.md)) adds
`-f compose.yml -f compose.build.yml` and `--build`, which builds the
[browser app](server-configuration.md#browser-app) along with the server and
takes several minutes. Either way an open browser tab fetches the new app in
the background and switches to it on a later load, or by itself once it is
hidden and idle.

Changes that need you to act before an upgrade are listed here, newest first.

**Coming from a server older than 0.5.0.** This release starts a new
[data generation](#data-generations). It refuses to start on the old database,
changes nothing in it, and prints a message that links to this page. Nothing
migrates the old data: the new server starts on an empty database and an empty
blob directory, and the old ones stay as they were if you keep them. Give it a
new one of each. On an empty database it refuses a blob directory that still
holds the old blobs, see [Blob directory](#blob-directory). With compose, remove
both volumes as [Data generations](#data-generations) shows, not only
`mindstream_postgres`.

Nothing on the server carries over. Accounts, shared folders, invite links and
signup codes are gone, and each account holds one vault. The notes come from
the apps: 0.5 imports each device's notes on its first start and uploads them
once its user has created their account again. With `MINDSTREAM_SIGNUP` at
`closed` or `invite`, make a signup code for each person on the new server once
it runs, before they sign up.

Apps and server must both run 0.5 to sync. The new server refuses a 0.4 app
when it signs in, creates an account or syncs. The app says to update it when
someone signs in, creates an account or chooses **Sync now**. Its automatic
sync fails without a word. It stays signed in, and its notes stay on the
device. A 0.5 app on the old server stops syncing and says the server needs
updating. Either way the notes on each device wait there, so you can update the
server before or after the apps.
[Moving to 0.5](moving-to-0.5.md#updating-a-household-or-team) tells your users
what to do in each case, and in which order to bring their devices over.

To go back, stop the new server and run the old version on the old database and
blob directory. Apps have to be back on 0.4 to use it.

**Coming from a server older than 0.3.0.** Storage counts keys, names and
references besides content, so the first start recounts every collection and
accounts show a little more in use. An account close to its limit may end up
over it. Nothing is removed, but only deletions go through until there is room,
so raise the limit first if that matters. Accounts without limits are not
affected. Signing in no longer says that a username does not exist, so app
versions before 0.3.0 show "Wrong password." for a mistyped name.

## Data generations

The database records which generation of server data it holds. A release whose
data older servers cannot use, or that cannot use theirs, starts a new
generation. 0.5.0 starts generation 2. Releases before it are generation 1 and
never recorded one.

Before the server or one of its commands changes anything, it compares the
database's generation with its own:

- An empty database gets this release's tables and generation.
- The same generation starts as usual.
- An older generation, or a database without one, is refused with a message
  and a non-zero exit. Nothing is changed.
- A newer generation is refused the same way. Update the server.

To keep using the old data, go back to the server version you ran before. Its
database is as it left it.

To start over, point the server at an empty database and an empty blob
directory. With the compose setup, back up both volumes first if you may want to
go back, then from the directory that holds `compose.yml`:

```sh
docker compose down -v
docker compose up -d
```

`down -v` deletes both of that stack's volumes.

Without compose, set `MINDSTREAM_DATABASE_URL` to a new database and
`MINDSTREAM_BLOB_DIR` to a new directory. The old database and blob directory
belong together: keep both to go back, or remove both.

Apps follow the same line. Apps before 0.5.0 speak protocol 1, which
`/api/v1/mindstream/info/` reports as `protocol`. This server speaks protocol
2, and neither side talks to the other. Update the app on every device that
connects to it.

## Blob directory

A blob directory belongs to one database. The server deletes blobs that no row
in its database uses, so on the wrong database it would delete them all. On the
first start, the server writes an id into `database.id` in the blob directory
and the same id into the database, and every start compares the two.

The server and its commands refuse to start with a message that names the blob
directory and the database, and change nothing, when:

- the database is new and the directory holds blobs. This is a 0.4 server's
  directory, or one whose database was removed or replaced, for example by
  removing only the `mindstream_postgres` volume.
- the directory's `database.id` is not the database's id, or the database is
  new and the directory already has a `database.id`, even with no blobs in it.
  Another server may still use that directory, even an empty one. Remove
  `database.id` only if no server uses the directory any more, for example
  when a first start stopped before it finished. Otherwise use a new directory.
- the database has an id, and the directory holds blobs but no `database.id`.
  The message says which id to write into the file if the directory does
  belong to that database, for example when it was restored without the file.

There are two ways forward. Point `MINDSTREAM_BLOB_DIR` at an empty directory
to start without that data, or point the server at the database the directory
was used with, restored from a backup if need be. An empty directory without
`database.id` gets the database's id.

The secret key in the directory is not checked. A new database with an old key
starts and uses that key, which does no harm: nothing in a new database was
sealed with another one.

## Threat model notes

What the server deliberately does not defend, so nobody is surprised:

- The server hands the browser app its code on every load. Whoever controls the
  server or its reverse proxy can change that code, and changed code can read
  everything the browser app holds. The installed app loads no code from the
  server. `MINDSTREAM_WEB_APP=false` serves no browser app.

- Signing in does not say whether a username exists, but on a server with open
  signup, taking a name does. Any signed-in account can look up others to address
  invitations, at 30 names a minute and with 20 names that turn out to be nobody's
  a day by default. Usernames appear in sharing dialogs anyway.
- A removed member keeps the ciphertext they already synced. The server stops
  serving them anything new, but cannot take back what they have.
- Password guessing is held back per address (10 a minute by default) and per
  account (10 wrong passwords in 10 minutes). A botnet that spreads a few
  guesses per address per account stays under both; length and a second factor
  are what stop it.
