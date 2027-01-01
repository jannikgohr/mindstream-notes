# Security review

The trust boundaries, and the risks we accepted instead of fixing. Every finding
from the September 2026 codebase audit and the October 2026 sync server pen test
is fixed, apart from the residuals below. `git log` on this file and on the
removed `docs/internal/audit-2026-09.md` and `docs/internal/pen-test-2026-10.md`
has the original reports and the reasoning behind each fix.

For the by-design trade-offs the sync/history model carries see
[limitations.md](limitations.md); for how the pieces fit together
see [architecture.md](architecture.md).

## Trust boundaries

The three that matter:

1. **Server operator** — sees ciphertext and all routing metadata.
2. **A share recipient** — holds the room key and can author content your
   client ingests.
3. **A revoked/downgraded member** — someone who _used_ to hold the above.

Pages framed inside the app window, such as a drawing's web embeds, must not
reach app commands. On Android the app takes commands from the main frame only
(`MainFrameIpc.kt` in the Android project replaces the stock bridge at
startup), so check it again after upgrading the webview runtime.

A drawing's web embeds load only from sites on a built-in list and sites the
user allowed (`src/lib/freeform/embed-policy.ts`). The rule holds for every
drawing, not only shared ones, because a document cannot prove that nobody else
ever edited it: one that left a shared folder keeps the embeds its members
added, and an embed can be copied from one drawing to another.

A link in a note leaves the app only if `src-tauri/src/external_url.rs` lists it.
An app belongs on that list only if its links cannot run a command or open any
file. OmniFocus is left out because `omnifocus://localhost/omnijs-run` carries
a script. The app decides what a listed link does, so the list cannot rule out
one that changes or trashes an item in that app, one that a plugin there adds,
or an x-callback link that has the app open a second address.

The [local API](../local-api.md) listens on loopback only and refuses requests
with a web page's origin or a host name that is not this machine's, so a page
cannot reach it through DNS rebinding. A token is bound to one vault, its
folders and its permissions, and no token reaches `/admin`. The boundary is the
token, not the user: a process of the same user can read `api-endpoint.json`,
and could open the vault's database anyway.

## Accepted, not fixed

- **Random 96-bit IVs under a long-lived room key.** Reaching the birthday bound
  needs ~2^32 frames under one key, which an editing session will never
  approach. Revisit only if key lifetimes change.
- **The server sees who edits what, and when.** It knows which account is in
  which room, and frame timing and sizes reveal editing activity per room,
  though contents are ciphertext. Inherent to a server you self-host.
- **The server enforces write permission in rooms**, as it does at rest. A
  malicious server working with a read-only member could inject live edits. The
  server on its own still cannot read anything; what the member can read, they
  can hand over anyway.
- **A removed member keeps the keys they already had**, the key of each note's
  room among them. The server stops serving them the folder and its rooms. A
  server working with a removed member could let them go on reading. Ruling
  that out means a new key for the folder, everything in it encrypted again
  and every remaining member invited again, which Etebase has no way to do.
- **Storage limits leave out collection uids and Postgres's per-row
  overhead.** Both are small and bounded by the collection limit, unlike the
  keys and names a client chooses, which are counted.
- **A refused upload is read to its end, up to 1 GiB a request.** Once a
  handler has begun reading a signed-in caller's body and stops short, over
  the size limit for one, the server reads the rest and throws it away before
  it answers. Otherwise the client, still writing, loses the answer to the
  reset of a closed connection. Nothing is kept in memory and the slow-body
  deadlines still apply, but it costs inbound bandwidth. The routes that read
  a body before anyone is signed in close on the rest instead, so a stranger
  cannot make the server read for them.
- **Slow readers on several addresses can fill the response budget.** A
  client that takes a response at just over 16 KiB a second keeps it in memory
  for up to about half an hour, and asking again starts another. One address
  may hold `MINDSTREAM_MAX_RESPONSE_BYTES_IN_FLIGHT_PER_ADDRESS` (128 MiB), so
  four addresses fill the default 512 MiB, and every other response over
  64 KiB is answered `503` until they stop. Responses that large come from
  reading synced data, so it takes a signed-in account. Accepted because the
  budget does its job, keeping memory bounded: the health check, sign-in and
  small syncs still get through, and the app retries a `503` later without
  losing anything. See
  [Timeouts](../server-configuration.md#timeouts) and
  [Response size](../server-configuration.md#response-size).
- **A recovery grant lasts ten minutes.** Once the recovery key, and the
  second factor if there is one, are accepted, the server hands out a grant
  for setting the new password. Whoever holds the grant and the recovery key
  can finish the reset in that time, as long as the account still has the
  second factor it had when the grant was issued. Turning one on, replacing
  it or removing it stops grants issued before; turning one on and off again
  in those minutes leaves the account as it was, and the grant good. A new
  recovery key ends it too, because finishing takes a signature from the
  current one. A new password does not, since the reset replaces it anyway.
  Test:
  `turning_on_a_second_factor_voids_a_recovery_already_opened` in
  `backend/server/tests/security.rs`.
- **An invite link grants access to whoever holds it**, until it is used up or
  expires.
- **A managed account can be locked out for good.** With the authenticator
  and the backup codes lost and no signed-in device, there is no way to add a
  device again. A self-hosted administrator can reset the second factor.
- **A signed-in account can tell which usernames exist.** Inviting someone needs
  their public key, so the profile lookup and `POST /invitation/outgoing/` have
  to answer differently for a name nobody has. Both count against
  `MINDSTREAM_LOOKUP_RATE_PER_MINUTE` (30) and
  `MINDSTREAM_UNKNOWN_NAMES_PER_DAY` (20) per account, and past either they
  answer `429` for any name. Guessing runs out after 20 misses; a list of mostly
  real names goes on at 30 a minute. Both limits live in memory and reset when
  the server restarts. Tests: `looking_up_names_is_held_to_a_rate` and
  `guessing_names_runs_out` in `backend/server/tests/access.rs`.
- **Signup says whether a username is taken.** Sign-in answers the same for a
  missing name as for a wrong password, with a decoy salt and a 100 ms floor,
  but on a server with open signup, taking a name still answers
  `409 user_exists`. Closed and invite-only servers give that answer only to
  someone holding a signup code or an invite link that may create accounts.
  Someone watching one name sees its salt change when an account takes it, and
  the timing was only measured over loopback.
