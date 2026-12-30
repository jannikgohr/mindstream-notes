# Sync server design

The sync server in [backend/server](../../backend/server/README.md) is one Rust
program on Postgres. It holds storage, accounts and the live rooms for every
kind of note. The app talks to it through the
[etebase-rs fork](../../vendor/etebase-rs), so what Etebase encrypts and signs,
and how, is unchanged: the account keys, collection and item encryption,
chunking and the invitation exchange. Everything around that is this server's
own: which routes exist, what they batch, what it pushes and how the app lays
its data out.

Running and configuring it is in [self-hosting](../self-hosting.md),
[server configuration](../server-configuration.md) and
[server administration](../server-administration.md). Its tests are in
[developing the sync server](server-development.md).

## Decisions

| Area     | Decision                                                                                                   |
| -------- | ---------------------------------------------------------------------------------------------------------- |
| Client   | Keep the Etebase client library and its encryption. Stock Etebase servers need not work with the app.      |
| Server   | One server hosts storage, auth and the live rooms for every note kind.                                     |
| Server   | Written in Rust, fresh, not ported from the Python reference server.                                       |
| Server   | Postgres is the only database, for self-hosted and managed alike.                                          |
| Server   | Each server hosts the browser app at its own origin, built from the same checkout. No CORS.                |
| Server   | Licensed AGPL. The app stays MIT OR Apache-2.0.                                                            |
| Data     | One collection per space: one for the vault and one for each shared folder.                                |
| Data     | A breaking release raises the data generation. A server refuses any other generation and converts nothing. |
| Rooms    | The server enforces write permission. Peers do not check signatures.                                       |
| Rooms    | No key changes when a member is removed. The server keeps them out of the folder and its rooms.            |
| Sharing  | Invite links, including signup on self-hosted servers.                                                     |
| Accounts | Sessions are per device. There is no silent token refresh.                                                 |
| Accounts | Two-factor sign-in with TOTP, compatible with the common authenticator apps.                               |
| Accounts | A recovery key. Recovery still requires the second factor when one is enrolled.                            |
| Accounts | No reset of the second factor by email.                                                                    |
| Accounts | A signed-in device plus the re-entered password may enrol a new authenticator.                             |
| Managed  | The `managed` server type will run on this server, with account limits, paid subscriptions and tiers.      |
| Managed  | The owner of a space pays for its storage. Collaborators need no paid account.                             |
| Managed  | Limits and the interface that sets them are public. The program that takes payment is private.             |

## Shape

- **One source of truth.** Sessions, membership and commits live in one
  process. A commit publishes the collection and its new stoken, which feeds
  the change feed. A membership change reaches the rooms the same way, so the
  server can close that member's sockets at once.
- **Small chunks in the database, large ones in the blob store.** A note is
  usually one small chunk. Each large chunk is a blob of its own, flushed to
  disk before the write commits. A request writes several at once, or a photo
  of some hundred chunks would wait for the disk some hundred times.
- **Ready for a second node without running one.** Tickets are signed and
  short-lived, not held in memory. The change feed can ride on Postgres
  notifications. Rooms run on one node, and routing by room is the later
  step.
- **A version handshake.** Self-hosters upgrade the app and the server
  separately, so each side learns the other's protocol level and says clearly
  when one of them needs updating. The app reads the server's level from
  `/mindstream/info/` before it signs in, and again at the start of every
  sync, repair and share action, because a session outlives an update of
  either side and a protocol 1 server checks nothing. The client library names
  its own in a `Mindstream-Protocol` header on every request, and the server
  answers one on another level with 426 and the app's own words for it:
  `server_protocol_too_new` (update the app) or `server_protocol_too_old`
  (update the server). Apps before 0.5 name no level, and every route answers
  them the same 426 `server_protocol_too_new`, which 0.4.0 shows as "update
  the app" when it signs in or signs up. Signed in to a 0.5 server, 0.4.0 can
  remove its copies of shared folders, so it is stopped before it has a
  session. Only `/mindstream/info/` and the room and feed sockets take a
  request without the header: an app reads the level from the first, and a
  web view cannot set headers on a socket. The room takes a ticket and the
  feed a session, which only the other routes hand out.
- **A format per space, held by the server.** See [Formats](#formats).

## Data layout

Each space is one collection. The vault is a collection of type
`mindstream.vault` and each shared folder one of type `mindstream.shared`.
Folders, notes, attachments, signatures and favourites are item types inside
it. A note belongs to exactly one space. Moving it into or out of a shared
folder deletes it from one collection and creates it in the other.

Signatures and favourites belong to the account and live only in the vault. A
favourite names a note by id, whatever space the note is in, so each member of
a shared folder keeps their own and may mark a note they can only view. A
note deleted for good, by anyone, ends the favourite: the device that sees the
delete deletes the favourite's item too.

An account has one vault. The server cannot read a collection's type, so the
client says it is making the vault (`vault` in the create body,
`CollectionManager::upload_vault` in the fork), and a unique index on the
owner refuses a second one with 409 `vault_exists`, also when two devices
make theirs at the same moment. The insert comes before the plan's count of
collections, so a second vault gets `vault_exists` on a full plan too. The
device that is refused lists the vault that exists and uses it. Deleting a
vault clears its `vault` flag, so the account can make another. No
collection may have the uid `vault` (400 `reserved_uid`): that is the app's
local id for the vault space, and a shared folder's id is its uid.

The server cannot tell a note from an attachment, because an item's type sits
in its encrypted metadata. Two consequences follow:

- The server cannot leave attachments out of a pull, and it does not try. A
  new device downloads them in the background along with the notes.
- Account limits can only use what the server can count: bytes, spaces, members
  per space, blob size and sessions. It cannot count notes.

Locally a row belongs to a shared folder when its `space_id` is the uid of
the folder's collection. The collection is found by that uid in one fetch,
so there is no list of manifests to search and nothing a second collection
could claim.

The content of a shared folder's collection is a small manifest naming the root
folder. The vault's holds how long trash is kept, see
[Trash retention](#trash-retention). The
folder's name is the collection's name. Who owns the folder is not in either:
every collection the server lists carries `owner`, the username of the account
that created it.

One stream of mixed items cannot be applied in the order it arrives. The
server sends items in the order they last changed, so a folder renamed last
week comes after the notes it has held for a year, and an attachment comes
before the note it belongs to if the note was edited since. So the pull lists
what changed without content first, then fetches the content kind by kind in
batches: folders, notes, attachments, signatures, favourites. Each item is
downloaded once, memory stays at one batch, and every folder is in place before
the first note is applied.

The cursor does not move past a push, because another device's revision can
sit between the two, so the next pull lists the device's own push again. A
revision the device pushed itself, merged with nothing, and still has as live
(a note also with its key for that revision kept) is not fetched again.
`sync_items.pushed_etag` marks it until a pull has listed it, so a restart in
between changes nothing. Pulled revisions always are, on purpose: that repairs
rows written before what they depend on had arrived. A note that is the
revision already is not written again (see `sync/pull.rs`, `apply_at`).

A server restored from a backup lacks the items sent after it, and the devices
have them as sent. A row whose item is missing goes up again under its old uid
when somebody changes it, with the folders it is in and the attachments it
shows. Nothing goes up without a change, so two devices never race to fill the
server. A missing item always means a restore, because a deleted one keeps its
record. When a row moves away from an item the server lacks, an item of the
type `ms-md-stand-in` goes up under that uid first. The move deletes it, and
that delete tells the other devices where the row went
(see `sync/push.rs`, `stand_ins`).

### What is kept

An item keeps its current revision and a set number before it, ten unless the
operator says otherwise. Older revisions go when a new one arrives. The app's
note history lives on each device and does not use them.

A deleted item keeps only the record that it was deleted. The client sends
that record without the item's chunks, which is where this fork of the client
library departs from upstream: there the chunks stay on the tombstone and a
server has to hold their content for as long as the tombstone lives.

That record stays for good, with its uid and its last revision's metadata.
The app depends on it in three places: a row's first item has a name taken
from its id, and a deleted one tells the next device to take the next name;
the metadata of a delete says where a linked move went and in what order;
and it carries the `came_from` of the revision it replaced. A purge of old
deletions, if one is ever added, has to leave these alone.

Content goes with the last revision that used it, from the database or the
blob store, and stops counting against the owner in the same transaction.
Chunks are shared between revisions, so a chunk is only removed once nothing
refers to it. Files are removed after the transaction commits. A crash in
between leaves a file nothing points to, never a row that points to nothing.

A write stores its file before the rows that point into it, and removes the
file again when it fails before committing. Whatever is left all the same, by
a crash or by a commit whose answer was lost, is found by a sweep every six
hours: a file older than a day that no row points into goes.

The exception that lets deletions past a full or lapsed plan holds for
deletions only. A revision that is marked deleted and still carries content
is a write, and so is one with more than 16 KiB of metadata. The same rule
decides whether a move may take an item out of its collection, whatever the
plan. So the app leaves the name, the one field without a bound, out of the
metadata of a delete.

## Sync

- **An idle check is one request.** A sync opens by asking the collection
  list, for the vault and the shared folders at once, what changed since the
  account's cursor. It then visits the spaces the answer names and the ones
  this device has something to send to, and no others. A visit is a pull,
  then a push. A sync that visits nothing is the one request.

  A collection counts as changed when an item in it did, when its own record
  did (a folder's name, or the key material of its live sessions), when a
  member's rights did, and for an account that has just joined it. A deleted
  collection is named as deleted, and one the account was taken out of is
  reported as lost. `idle_check_names_every_collection_a_device_has_to_visit`
  holds the server to each of these, since a case it missed would be a change
  no device goes to look for.

  Three rules keep the shortcut safe:
  - The account's cursor moves last, and only when everything the answer
    named was applied. A shared folder that failed, or a space holding back
    an item for a row whose move it has not seen yet, keeps it where it was,
    so the next sync hears of the same spaces again.
  - The cursor is dropped whenever the app opens its database. The first sync
    of every run asks about everything, visits every space, and removes the
    shared folders the full list no longer has. A change that was somehow
    missed costs one restart at most.
  - What a sync pushed is past the cursor it saves. The next sync is told
    those spaces changed and pulls its own changes back, once. That costs one
    request more than needed.

  The reachability probe goes only while the device does not know the server
  is there: before the first sync of a run, and after one that could not reach
  it. The probe gives up after six seconds, where a sync's own requests wait far
  longer, so being offline costs one short question per tick. Once a sync has
  gone through, the list it opens with is the probe.

- **A change feed makes it zero.** Each device holds one socket on which the
  server names the collections that changed and announces new invitations. It
  carries no data. The client reacts by running a normal sync. The periodic
  tick stays as a fallback, which mobile needs once the app is in the
  background.
- **A return checks the feed, not the server.** Timers stand still while a
  device sleeps, so after waking the tick can be a whole interval away and a
  dead feed goes unnoticed for up to 90 s. When the window gets focus, becomes
  visible or the network returns, the page calls `sync_on_return`. A feed heard
  within 35 s by the wall clock has told of everything, and nothing is sent. Any
  other is replaced, and the sync a new feed starts with is the only one. A
  return, or a sync that reaches the server again, starts an attempt no sooner
  than 10 s after the one before (`feed.rs`).
- **A change goes out when the user pauses.** The feed tells the other devices
  as soon as the server has a change, so the sender's tick was most of the
  wait. With the schedule on Live, triggers on the app's own connection hear
  each write that leaves a row to send, and the scheduler syncs two seconds
  after the last one, at most ten after the first, and at least ten after the
  previous sync it made for a change. That gap (`CHANGES_GAP` in
  `scheduler.rs`, `CHANGES_GAP_MS` in the browser's `account.ts`) bounds the
  extra load on the server. Rows a sync stores have nothing to send, so two
  devices cannot wake each other. A sync that failed or left something behind
  goes back to the tick, so an unreachable server is asked no more often than
  before. When the app or its tab leaves the screen, the page has the editors
  save and calls `sync_on_leave`, and a change that is waiting goes out at
  once: a phone stops a hidden app after a few seconds. That is one sync per
  leave, and none without a change.
- **A push fetches what it builds on by the batch.** A push builds the next
  revision of an item on the item as the server has it, and asks for those by
  name, a batch per request. Notes come as their revision alone when the key of
  their live sessions is already on the device, from this sync's pull or the
  sealed cache. The cached key must name the same item and revision; otherwise
  the content is fetched to read its current key. Folders, attachments,
  signatures and anything about to be deleted come as their revision alone
  too, so replacing an 8 MiB attachment does not download the old 8 MiB first.
  A conflict retry reuses the item it fetched to merge.
- **Stoken order must match commit order.** If two transactions commit out of
  order, a device whose cursor has already passed the slower one never sees it.
  One counter orders every change on the server, and a writer takes its lock
  as the last step before committing. A lock per collection would not be
  enough, because a single cursor covers every collection a client has. The
  price is that commits happen one at a time across the server. If that ever
  limits throughput, cursors can be handed out from a watermark of finished
  transactions instead.
- **An acknowledged push must survive a power cut.** The client records a
  note as pushed when the server acknowledges it, so a lost commit would never
  be sent again. Commits are flushed to disk before they are acknowledged.
- **A list and its cursor come from one snapshot.** The collection list reads
  what changed, what was removed and the cursor it hands back in several
  statements. Under the default isolation a change committing between two of
  them is behind the new cursor without being in the answer, and the device
  never sees it. The list runs in one repeatable-read transaction.
- **A response has a size.** A response is built in memory, so the content it
  carries is held to a budget, 32 MiB unless set otherwise. A list ends its
  page early. A request for named items answers with content for as many as
  fit, from the first, and the uids of the chunks for the rest. The client
  asks for those again, which puts one of them first, and fetches chunk by
  chunk the item that comes first and still has no content. A fetch of one
  item does that inside the client library. A revision may name a chunk once.
- **What is acknowledged is on disk, files included.** A blob is written
  under another name, synced, renamed, and its directory synced before the
  upload is answered. The store is the `object_store` crate with syncing
  turned on, which also leaves the way open to S3. The key that seals the
  authenticator secrets is created the same way and by a hard link, which
  fails if the name is taken, so two servers starting at once cannot each
  write their own.

## Trash retention

A purge deletes for good on every device, so the account decides how long trash
stays and not each device. The value is `trash_days` in the content of the
vault's own record, a JSON object, with zero for forever (`sync::retention`).
Apps before 0.5.2 never write that content after making the vault, and fields
an app does not know go back up as they came. A record that does not read is
left alone, and trash is kept.

- **No value means keep.** So does a value no sync has confirmed within the last
  hour, or since the app started. Another device may have changed it.
- **A pulled folder that is in the trash ends that word** until a sync ends with
  every shared folder pulled, so none that waits for a newer app. Its notes come after it, and a purge before them
  would leave them at the top, out of the trash.
- **A new vault starts with 30**, unless the device that makes it holds trash
  older than that. Then the record stays empty.
- **In an account without a value**, a device where the user chose one writes it.
  Elsewhere the first device that finds trash older than its setting asks, and
  the answer becomes the value.
- **The setting a device signs in with counts once**, and only if it keeps trash
  longer than the account does. After that the setting shows the account's
  value, and a change to it is a change for the account. The value a sign-out
  leaves in the setting is no choice of the user's, so only a change made since
  then is offered at the next sign-in.
- **Two devices change it at once.** The server refuses a write based on an old
  copy of the record. The refused device reads the new value, and its own change
  stays only if it keeps trash longer. Otherwise its setting shows what the
  other one chose.
- **A shared folder follows its owner's account**, since only the owner's
  devices purge it.

Without a session, a vault that holds an account's data purges nothing, whoever
ended the session: the deletes would reach the account at the next sign-in. The
vault's collection stays known after a sign-out, which tells the two apart
(`trash_retention::in_force`). A vault that never had an account goes by the
device's own setting.

## Formats

Each collection has one integer format, the shape of the items in it, in the
`format` column and in every collection the server lists. It rises only for
changes an older app cannot read. Format 1 is the first. Format 2 (0.5.2)
keeps the items' shape. Every app at format 2 honours a note's version
(`payload_schema`, see `storage-core/src/note_schema.rs`): it shows a note of
a version it does not know read-only and never writes that note's content.
0.5.0 and 0.5.1 do not, and would write over such a note, so the raise keeps
them out of every space a newer app owns.

- **An older app keeps what it does not know.** Every payload and every
  item's metadata is a msgpack map. The app keeps the keys it does not know
  (`sync::payloads::Unknown`): a pull stores them with the row in
  `unknown_fields`, and every revision the app writes of that item carries
  them back unchanged, next to its own edits. A delete keeps the metadata it
  had, but for the name. Where two revisions meet, in a pull into a row with
  unsent changes or in a push retried on a newer revision, the server's side's
  unknown keys stand. A conflict copy is a new note and starts without any. A row moved
  to another space takes them along, as does an attachment copied there
  under its id, and a backup restore or merge keeps them with the row. A
  push first takes in a revision written since the app's pull, a note's by
  merging it and any other kind's by applying it as the pull does, so its
  unknown keys stand as on a retry. One gap remains. An attachment copied to
  another space keeps its payload's unknown keys and not its metadata's, so a
  field about an attachment goes in its payload.
- **An added field needs no raise** when it is optional, an app that lacks
  it behaves correctly without it, and it can stay as it was while an older
  app edits the item: a folder's colour can, a count of what the folder
  holds cannot. Note content that has to follow edits belongs in a Yjs
  document that merges, such as the editor's or `plugin_data_state`. A new
  item type needs no raise either: an older app passes its items over
  without a word and pulls the space from the start once it learns the type
  (`sync::later_kinds`). An
  existing item never changes its type: an older app would go on writing it
  as the row it had. A new version of a note's shape (`payload_schema`) needs
  no raise from format 2 on: an older app opens such a note read-only, and a
  pull that brings it never merges it with an edit of another version.
- **A raise is needed** to change what an existing key means or holds, make
  a new key required, change the encoding, or rely on an older app to update
  a field when it changes the item.

- **A write names its format.** The client library sends the format it reads
  and writes in a `Mindstream-Format` header. An item write that names a lower
  format than the collection's is refused with 426 and `format_too_old`, one
  that names a higher one with 403 and `format_not_raised`. A missing header
  counts as 0. So an app too old for a space cannot damage it even when its
  own check fails. The owner's delete of the whole collection is the one
  write let through at any format: nobody reads what it writes, and Stop
  Sharing must not fail for a raise that lands between its last pull and
  the delete. A new collection starts at its creator's format.
- **Only the owner raises it, and never down.**
  `POST /collection/{uid}/format/` raises it to the caller's format, moves the
  collection's cursor so the other devices list it, and refuses anyone but the
  owner, admins of a shared folder included, the way deleting the folder is
  refused. For the vault the owner is the account, so any of its devices may.
  A member cannot lock the others out of a folder by raising it.
- **The app decides per space** (`src-tauri/sync-core/src/sync/format.rs`). A space at a
  newer format is paused: no pull, no push, its local edits wait, and the
  other spaces sync. One at an older format is raised by its owner's app, after
  the upgrade steps for each format in between have run; a member's app pulls
  it and holds its own changes back until the owner's app has raised it. The
  window gets a notice for each, in the `formats` of `sync-completed`. While
  any space is held back, the account's cursor stays where it is, so every
  sync visits that space again and the notice stays up.
- **Rooms go by the same format.** A room ticket is refused like an item write
  from an app at another format than the space's. A raise closes the space's
  rooms; every client asks for a new ticket when its room closes, and only
  one at the new format gets it. A ticket names the format it was issued at,
  and the checks at admission and once inside refuse it after a raise. The
  recheck after the listener reconnects compares the format each socket was
  let in at with its space's, so a raise the server missed closes the room
  then.
- **Not tied to the server's version.** One server holds spaces of every
  format, and the rules above are the same for all of them.

## Live rooms

A room is a collection plus an item. The server knows both, and it knows who is
a member at which access level.

1. The Rust side, which holds the session, asks the server for a ticket for one
   note. The ticket is signed, lasts about 30 seconds, and names the session
   and the room. Access is read from the database when the socket opens, so a
   ticket cannot carry access that has since changed.
2. The WebView opens the room socket with the ticket. The session token never
   reaches the WebView or a URL.
3. The server admits members and sends each socket a roster with usernames
   taken from sessions.
4. Each frame carries a class the server can see: an update to the document, a
   request for state, or presence. The server drops updates from read-only
   members. Receivers act on the class the server saw, so a read-only member
   cannot hide an update inside a presence frame. Read-only members do send
   presence, so writers see who is watching.
5. A joining client asks the room for the document. Each writer answers the one
   who asked and nobody else, and the server passes on ten requests for state
   per socket in ten seconds and drops the rest.
6. When a member is removed or downgraded, the server closes or downgrades
   their sockets immediately. When a session ends, the sockets it opened close
   with it. When a note or its collection is deleted, which is how an owner
   stops sharing a folder, its rooms close and no ticket opens them again.

The server learns that a session or a membership ended from a notification
on a database connection, and that connection can drop. So it does not rely
on having heard:

- When the connection comes back, it asks the database about the session and
  the membership behind every open socket, room or feed, and whether the note
  behind each room is still there.
- A socket is asked about once more after it is registered, because a session
  can end between being let in and being findable.
- Everything is asked about again every five minutes regardless.
- If nothing can be asked for a minute, every socket is closed with a code
  that tells the client to come back. A server that stops closes them with the
  same one.

A peer that reads too slowly is dropped once more than a set amount is
waiting for it. The amount waiting is judged before a frame is added, so one
frame of the largest size the room accepts cannot by itself drop a peer that
was keeping up.

Frames stay encrypted under the per-note key, which comes from the note alone.
The server relays ciphertext and never reads it. A sync brings every note's key
with the note, and the device keeps it in a table of its own, sealed under a
key derived from the secret the operating system's keystore holds for the
signed-in session. Opening a note reads it there and asks the server for the
ticket alone. Signing out deletes the secret and the rows, so a signed-out
device has nothing it could enter a room with. A backup leaves the table out.
Deriving the room key from the collection's key instead was not taken: it
changes what a key is derived from for a saving the kept key already makes.

**The trust this places in the server.** The server, not the peers, rejects
unauthorised writes, which is the same trust Etebase asks for at rest. A
malicious server working with a read-only member could inject live edits. The
server on its own still cannot read anything. It also learns which user is in
which room.

## Sharing

Sharing a folder is one invitation, one membership and one accept.

- **The name is visible before accepting.** It lives in the collection's own
  metadata. The server returns that metadata with the invitation, and the key
  inside the invitation decrypts it. Reading it accepts nothing.
- **Invitations are pushed** over the change feed, and the app lists them
  again whenever the feed connects. An invitation that arrived while the
  socket was down is in no collection, so no sync brings it and no later
  message mentions it.
- **Only a shared folder is offered.** An invitation to a collection of any
  other type was made by another program. The app neither shows nor accepts
  it, so nobody can put a collection of their choosing among a user's.
- **The root is a claim.** The manifest names the folder at the top of the
  share, and whoever shares writes the manifest. A device marks a folder as
  the shared root only if that folder arrived through the share. Otherwise a
  manifest naming someone's own folder would mark it as shared with them,
  and on a read-only share lock them out of it.
- **The server names the owner.** Any admin can rewrite the manifest, so a
  name in it proves nothing. The app takes the owner from the collection's
  `owner`, and treats a folder as its own only when that is the signed-in
  account and the server lists it as admin. That decides who is offered Stop
  Sharing instead of Leave, who purges the trash, and whose full storage a
  sync notice names.
- **Inviting someone else moves nothing.** Sharing a folder moves its rows
  into the folder's collection once. What is added later inherits the scope
  as it is added, so a second invitation has nothing to move.
- **Member changes are one request** and take effect in open rooms
  immediately.
- **Only an admin changes the folder itself.** The collection's own item
  holds the folder's name and the manifest, and marking it deleted ends the
  share. Writing it takes admin access, as inviting and removing members do,
  not just write access to the folder's notes. Marking it deleted takes the
  owner, who pays for what it holds.
- **Stopping sharing takes everyone else out.** Deleting the collection ends
  every membership but the owner's, the way removing a member does, so the
  server stops serving the others and their devices are told. Invitations
  not yet answered and links not yet used are withdrawn.
- **A deleted collection is gone for good.** Everything in it but its own
  item is dropped in the same transaction, and stops counting against the
  owner, as a space and in bytes. The app has moved the owner's copy into
  the vault by then. Nothing more can be written to it, chunks, invitations
  and links included: the only write it takes is its own item, deleted
  again.
- **An invitation is only as good as its sender.** It is accepted on the
  authority of the admin who sent it. Accepting checks that the sender is
  still an admin of the space on an account that is still enabled, under the
  same lock that removing a member takes. An admin who is removed or
  downgraded has their pending invitations withdrawn. A claim on an invite
  link follows the same rule.
- **Keys are remembered.** The server hands out every public key: a
  recipient's when a folder is shared with them, a sender's with their
  invitation. A server that handed out a key of its own could read what is
  shared, or stand in for a sender. Nothing proves a key on first sight, so
  the app keeps the first key it relied on for a name on a server, in the
  local database, and holds back anything that comes with another one.
  - Inviting someone whose key changed creates and sends nothing until the
    user, shown both keys as digits, says to share with the new key.
  - An invitation from a changed key is shown with the same warning, and the
    backend refuses to accept it without that choice, so the rule does not
    rest on the UI.
  - A key is kept at the moment it is relied on: when an invitation to it is
    sent, or one from it is accepted. Looking at a key keeps nothing.
  - Account settings show the account's own key as the same digits, for two
    people to compare over another channel. A key only changes when an
    account is made again, so a warning is rare and worth reading.
  - An invite link needs none of this. Its content is sealed to a key that
    only the link's holders can derive, so the server could not have made it.

**Who may write a row.** A pulled item says which local row it is by the id
in its payload, and ids travel with rows from space to space. That is what
lets a note keep its history when its folder is shared. It also means that
someone who can write to a folder shared with a user, and who knows the id of
one of that user's own notes, could put an item with that id into the shared
folder and have it overwrite the note and pull it into their folder. Ids are
random, so they have to be learned, for instance from a note that was once in
a folder the two shared.

The rule, in `sync::claim`: an item may write a row that is in its own space.
It takes over a row of another space only when both ends of a move name each
other. A note or folder that moves goes up in one request,
`POST /api/v1/collection/{uid}/item/move/`: the new item in the collection
of the path, and the delete of the item it leaves in the collection named
with it. The server commits both or neither, each with the checks a
transaction to that collection gets (write access, etags, format). It cannot
read either half. The deleted revision keeps its encrypted, signed metadata,
which says which item the row went on as and the order of the move; the new
item's content says which item it came from. A device takes a row over for an
item only when the delete it saw where the row was names that item, and the
item names the one deleted. An item that only says it came from a row gets
nothing, so a member who can write to one shared folder cannot pull a note out
of another space into it. The one exception is the account's own vault, which
nobody else can write: its item is believed about where it came from when a
move this device has not sent yet starts there, which is all a device has to
go by when the folder the row left was deleted since.

A lineage id made by the server was rejected for the same reason: a server
working with a member could put a private note into a shared folder by it.

The same holds for what an item names besides itself. A note or folder names
the folder it is in, and a pulled one is put in that folder only when it is
in the item's own space. A folder of another space counts as none, and the
row sits at the top of its space on every device, with its item left as its
author wrote it. Otherwise a member could file rows into a folder of
someone's vault, and the app, which carries a row into the space of its
folder, would take them out of the share and into the vault. A row changes
space only by a linked move, or when its folder moves away from it: by a move
on this device, which still takes what arrives for the folder until it is
sent, or by a linked move pulled here. The top folder of a share keeps a
parent outside it on the owner's devices only. An attachment names the note
that owns it (`AssetPayload.owning_note_id`), and 0.5.0 skips one whose owner
is not a note of its own space. The field is required: an app that stops
needing it still has to write a live owner, or raise the format.

Two things make the rule safe to enforce:

- **A move is one commit.** No device ever finds the row in both spaces, or
  in neither, between the two halves.
- **A refused item is tried again.** Spaces are pulled one after another, so
  a device can meet the new item before the delete. Refused items are kept
  until every space has been pulled and then applied. If one is still
  refused, the space's cursor stays where it was and the next sync pulls the
  item again, for at most three syncs that pulled every space. After that it
  is dropped and logged: it was not a row on its way anywhere. A sync in
  which a shared folder failed does not count, as the delete may be there.

Two moves of one row made apart both start from the same item, and the
second to go up finds it gone or changed, which fails its etag check. That
device then decides by the order the two moves carry (see
`mindstream_storage_core::moves`) and either gives way or goes on from where
the other move put the row.

### Invite links

An invite link lets someone join without the owner knowing their username, and
on a self-hosted server without an account existing beforehand.

- The owner's client creates a random secret and derives a box keypair from
  it, then sends an ordinary invitation to that keypair's public key. The
  server stores it with an expiry and a use limit.
- The link carries the link id and, in its fragment, the secret. The fragment
  never reaches the server.
- The client derives a second key from the secret, one that signs, and gives
  the server its public half. Every request about a link carries a signature
  made with it over the action, the link id and the caller's username. A link
  id alone therefore gets nothing, which matters because ids pass through
  address bars, logs and chat previews.
- To claim, the recipient signs in, derives the keypair from the secret, opens
  the invitation as it would any other, and accepts. The server creates the
  membership and counts the use in one step.
- Looking at a link needs the secret and no account, so the app can show who
  invites the person to what before they sign in or sign up.
- A link gives read or write access and never admin. It stops working when its
  maker stops being an admin of the space.
- The landing page is the same for every link and never looks one up.

Signing up where signup is not open takes one of two things in the signup
request: a code an administrator made on the command line, good for one
account, or proof of a link that was made to allow it. `closed`, the default,
takes codes only; `invite` takes such links too, and any admin of a space may
make one; `open` takes anyone. The app holds back a link for another server
and offers to switch to it, and never opens or joins a link to a collection
that is not a shared folder.

**Opening one from outside the app.** A link is a web address on the server
that made it, so a browser opens it and shows the server's page. That page
offers the same link under the app's own scheme,
`mindstream-notes://join?link=…`, built in the browser and sent nowhere. The
operating system hands such an address to the app: as its argument when that
starts the app, and through the instance already running when there is one.

- Any program on the device can open an address under the scheme, with any
  link inside, so nothing is asked of a server until the user presses
  "Continue". An address that carries no invite link opens nothing.
- The desktop app is a single instance for this: a second launch hands its
  arguments to the first and ends. Builds that run on a data directory of
  their own, as the test suite's devices and a developer's second vault do,
  are left out.
- The installer registers the scheme. The app never registers it at run time,
  so a build run from a checkout cannot take the scheme away from the
  installed app.
- Mobile is not covered. A phone opens links through verified web addresses,
  one domain at a time, which a self-hosted server does not have.

What an invite link and the app's address look like is written down in
[protocol/links](../../protocol/links), with examples that the client library,
the app's window, the app's start-up code and the server's page are each tested
against.

## Accounts

### Device sessions

Signing in creates a session for that device. The server keeps a hash of its
token, a name and when it was last used. A session no device has used for a
number of days ends by itself (`MINDSTREAM_SESSION_IDLE_DAYS`); a running
device syncs, which counts as use.

There is no silent refresh. A rejected token is never answered by logging in
again with the stored main key: the key is equivalent to the password, so
that path would bypass a second factor. A sync that meets a rejected token
signs the device out, keeps its notes, and says so in a notification. That is
`run_session` in [sync/mod.rs](../../src-tauri/src/sync/mod.rs) and
`end_session_locally` in [auth/mod.rs](../../src-tauri/src/auth/mod.rs). It
signs out only the sign-in the refused request was made with: someone who
signed in again while it was out stays signed in. The
change feed asks for that sync the moment the server closes its socket, so the
device notices within a second.

Ending a session closes its rooms and its change feed at once. A new password
or a new authenticator ends every other session, since a password is often
changed on the suspicion that someone else knows it. A reset with the recovery
key, or the account being disabled or deleted, ends all of them.

Everything that reads an account's credentials and then acts on them takes
the account's row lock first: signing in, a new password, setting up or
removing an authenticator, a reset with the recovery key, and the
administrator's reset. Without it a sign-in that verified the old password
could create its session after the password change had ended the others, and
the old password would have outlived its replacement.

### Two-factor sign-in

TOTP with the parameters every authenticator app honours: SHA-1, six digits, a
30 second step.

- The server asks for a code only after the password signature checks out, so
  it never reveals which accounts have a second factor. The code travels inside
  the signed login body, and each signed request answers a challenge of its
  own that the server takes once.
- The server rejects a time step it has already accepted, and stores the
  secret encrypted, since a secret it has to verify cannot be hashed. The key
  for that lives outside the database, so a copy of the database alone does
  not yield anyone's codes.
- After five wrong codes within ten minutes of the first, the account's second
  factor is locked until those ten minutes are up. The counts live in memory
  and reset when the server restarts. Devices already signed in keep working.
- Enrolment takes the password again and is in two steps: the server hands out
  a secret, and nothing changes until a code from it comes back.
- Replacing an authenticator asks for a code, unless the session asking
  signed in with one. That exception is the way back for someone who has lost
  the authenticator and the backup codes and still has a signed-in device.
- Second factors are stored in a generic table so passkeys can be added later.

What it protects: someone who has the password cannot get a session, so they
cannot download ciphertext, push changes or join rooms. It does not protect
content after a server breach, because the password alone still decrypts.

### Recovery key

The account's keys are one blob, a random account key plus the identity private
key, encrypted under a key derived from the password. The recovery key is 32
random bytes. The client derives two keys from it: one wraps a second copy of
that blob, the other signs a recovery request. The server stores the copy and
the public half of the signing key. A password change leaves the recovery copy
valid, because the blob itself does not change.

A reset takes two requests, because the client needs the recovery copy before
it can wrap the account keys under a new password. The first proves the
recovery key and the second factor and returns the copy with a grant good for
ten minutes. The second carries the grant, the new keys and a new recovery
key. The grant exists because a code works once, so the second request could
not show it again. It names the second factor the account had, and the reset
goes through only while the account still has that one. The server then revokes every session and refuses to keep a
recovery key that has been used.

The app sends the recovery key in the signup request itself, so an account it
creates never exists without the one it was shown. The server also accepts a
signup without one. With the password and the recovery key
lost and no signed-in device, the data on the server is unrecoverable, by
design.

## Managed service

The `managed` server type points at a placeholder address that does not
resolve and is not offered in the app. It will point at a deployment of this
server.

- **The owner of a space pays.** The server counts what each space stores,
  ciphertext and the keys, names and references with it, in the same
  transaction as the write and attributes it to the owner. Collaborators spend
  the owner's quota. A self-hosted server treats everyone as unlimited unless
  the operator sets limits.
- **A lapsed subscription means read-only.** Pulls and deletes keep working.
  Nothing is removed.
- **A limit is not a failed sync.** The server answers a write that goes over
  a limit with status 402 and a word for the limit. The app pulls as usual,
  pushes the spaces that have room, and leaves what was refused where it is,
  to go up with the first sync that can take it. It shows one notice for as
  long as the limit holds. In a folder someone else shared it names the folder
  and its owner, because the person typing can only ask them.

  A device that is over a limit asks again with every sync, which costs two
  requests each time. One note or attachment too large for the plan, the
  server or a proxy waits on its own: the push halves the request it was in
  until the rest goes up.

- **Both sides of a share must be on the same server.** A managed account
  cannot share with a self-hosted one.
- **Email verification** is put off until there is a managed deployment to
  verify addresses for.

Running a hosted service also brings duties this design only names: verifying
email addresses, deleting accounts on request, backups that can restore to a
point in time, and limits against abuse of open signup.

### Billing

Billing is a separate program that receives payment webhooks and writes
entitlements through the admin interface. It is not built. What it has to do,
and a stand-in that sets plans by hand, are in
[backend/billing](../../backend/billing/README.md).

The public repository does not carry a working billing program. Enforcing
limits and the interface that sets them stay in the public server, because the
managed service runs that same server and self-hosters can use limits too. The
program that talks to a payment provider will live in a private repository. It
is of no use to someone hosting for themselves, it changes with prices and
tiers that are nobody else's business, and how it catches abuse is better not
published. It reaches the server only over HTTP, as any other program could,
which is why this design treats it as outside the AGPL work. That last point
is a reading of the licence and worth checking with someone qualified before
the service takes money.

## Licensing and layout

- `backend/server` is AGPL. It is written fresh, from the protocol as the
  BSD-licensed client libraries speak it and from the reference server's
  observable behaviour. The owner stays the sole copyright holder, which keeps
  dual licensing possible and does not force the managed service to publish
  every change. Porting the reference server's source would give up both.
- The room protocol is written down once, in [protocol/room](../../protocol/room),
  under MIT OR Apache-2.0. Frames are decoded in the web view, in TypeScript,
  and the fake server the app's unit tests use is TypeScript too, so a shared
  crate would not cover the side that matters. The shared thing is a file with
  the numbers, example frames and one scripted conversation, and each side has
  a test that reads it: the server's hub, the server over real sockets, the
  app's room socket and the fake server. Changing the protocol means changing
  the file first, and the tests say which side has not followed.
- The app never depends on the server crate outside tests.
- Billing stays a separate program, outside the AGPL work.
- Outside contributions to the server need a decision before the first one
  arrives. Without a contributor agreement, relicensing is no longer possible.
- `src-tauri` stays its own Cargo package. A workspace at the repository root
  would move the target directory, which `test.yml` refers to by path.
- CI has a path filter so server-only changes skip the app matrix.

This section is a reading of the licences, not legal advice.

The risks this design accepts are in the
[security review](security-review.md#accepted-not-fixed).

## Not in scope

- Migrating data from an Etebase server
- Compatibility with stock Etebase servers or older app versions
- Sharing between servers
- A second server node
- Passkeys
- Tiers, prices and the payment provider
