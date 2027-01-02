# The command line program

`mindstream` opens a vault without the app's windows. Use it to read and write
notes from a terminal, to keep a vault in sync on a machine nobody sits at, or to
set vaults up from a script. It works on the same vaults as the app on that
machine.

The download is for Linux. Take the file starting with `mindstream-cli` from the
[latest release](https://github.com/jannikgohr/mindstream-notes/releases/latest),
unpack it and put `mindstream` where your shell finds it. On macOS and Windows,
build it in a checkout with `cargo build --release -p mindstream-cli` in
`src-tauri`.
`mindstream help` lists every command, and `--json` prints any answer as JSON.

The commands also work on a vault that the app or `mindstream serve` has open,
as long as it answers on the [local API](local-api.md): `serve` always does, the
app once you turn it on. Otherwise close the vault there first. Signing in and out
of a vault the app has open stays in the app. `serve` itself needs the vault for
itself.

## Vaults

```sh
mindstream vault list
mindstream vault create Agent
```

Every other command works on one vault. Name it with `--vault Agent`, or set
`MINDSTREAM_VAULT`. Without either, it is the vault the app opens next.
`mindstream vault use Agent` changes which one that is.

`vault delete` removes a vault and its notes from this device. What was synced
stays on the server.

## Notes and folders

```sh
mindstream folder create Projects
mindstream create "Plan" --folder Projects --content "- water the plants" --tags garden
mindstream list --folder Projects
mindstream search "water"
mindstream read "Plan"
mindstream append "Plan" --content "Done on Friday."
mindstream edit "Plan" --find "water the plants" --replace "weed the beds"
mindstream folder create Projects/Garden
mindstream move "Plan" Projects/Garden
mindstream rename "Plan" "Garden plan"
mindstream delete "Garden plan"
```

Name a note by its title, its path, as in `Projects/Plan`, or its ID. If two
notes fit, the command changes nothing and prints their IDs. `--file notes.md`
takes the text from a file, and `--file -` from standard input.

`edit --content` replaces the whole text, and `--title` and `--tags` the rest.
The version history keeps the text from before. `delete` moves a note to the
trash, where you can restore it in the app. Only notes for the Folio editor
[can have their text changed](local-api.md#changing-a-note).

```sh
mindstream attach "Plan" beds.jpg --alt "The beds in May" --after "water the plants"
mindstream save-image "Plan" asset_1f0c… -o beds.jpg
mindstream add-pdf report.pdf --folder Projects --tags work
mindstream read "report" --from-page 13
mindstream save-image "report" --page 2 -o page.png
```

`attach` puts a PNG, JPEG, GIF or WebP image below the passage you name, or at the
end. `save-image` saves an image by the ID that the note's text shows after
`asset:mindstream/`.

`read` prints the text of a PDF with what was marked on each page, and of a handwritten
note the text that was read from it. Long ones come in parts. `save-image --page` saves a
page of either as it looks, with the marks and the writing on it.

```sh
mindstream create-drawing "Orders" --file orders.json --folder Projects
mindstream edit-drawing "Orders" --file change.json
mindstream save-image "Orders" --page 1 -o orders.png
```

These draw boxes and arrows from a JSON file, whose fields are
[those of the local API](local-api.md#drawings) without the title, the folder and the tags.
`read --json` shows the IDs of what is in a drawing.

A change to a vault that nothing has open syncs with the next `mindstream sync`.

With a [token](#tokens) in the environment variable `MINDSTREAM_TOKEN`, these
commands reach what the token allows and nothing else. The vault has to be
open then. `MINDSTREAM_PORT` names the port of the local API if it is not 3736.

## Signing in

```sh
mindstream --vault Agent login --server https://notes.example.com --username agent
```

It asks for the password, and for a code if the account uses two-factor
sign-in. In a script, pass the password on standard input and the code with
`--code`. `mindstream signup` creates an account instead and shows its recovery
key once. [Keep that key](sync-and-sharing.md#your-recovery-key).

The password is never stored. What is stored is a session, sealed with a key
that goes into the system's keystore, as with the app. A server often has no
keystore. There, name a file for the key:

```sh
mindstream --vault Agent login --server https://notes.example.com \
  --username agent --key-file ~/.config/mindstream/agent.key
```

Only your user can read that file. Anyone who gets both the file and the vault's
folder can use the account until you sign the device out, so leave the key file
out of your backups. Use the keystore where there is one.

## Keeping a vault in sync

```sh
mindstream --vault Agent serve
```

This keeps the vault open and follows its sync settings until you stop it with
Ctrl+C. `mindstream sync` syncs once and ends.

It also serves the [local API](local-api.md) to programs on this machine that
have a token. `--port` chooses another port than the one in the settings, and
`--no-api` leaves the API off.

On Linux, systemd can run it. Save this as
`~/.config/systemd/user/mindstream.service`:

```ini
[Unit]
Description=Mindstream vault Agent

[Service]
ExecStart=%h/.local/bin/mindstream --vault Agent serve
Restart=on-failure

[Install]
WantedBy=default.target
```

Then run `systemctl --user enable --now mindstream`, and
`loginctl enable-linger` if it should run while you are signed out.

The vaults are in the system's folder for app data. On Linux, set
`XDG_DATA_HOME` to keep them somewhere else, such as a container's volume.

## Shared folders

`mindstream share list` shows the invitations that wait for the account, each
with the digits of its sender's key. Compare them with the sender over another
channel: their app shows them under **Settings → Account & Sync → Security**.
Then accept the invitation by its ID:

```sh
mindstream --vault Agent share list
mindstream --vault Agent share accept <id>
```

Nothing accepts an invitation by itself. If the digits differ from the ones
this device knows for that person, accepting stops until you add
`--trust-changed-key`.

## Tokens

A token lets another program use a vault over the [local API](local-api.md).
Name the folders it is for by path or ID, or pass `--whole-vault`:

```sh
mindstream --vault Agent token create "Shopping script" --folder Home/Shopping \
  --allow read,write --expires 90d
```

This prints the token once. Without `--allow` it may read and write; `trash` is
the third permission. Without `--expires` it is valid for a year, and
`--expires never` keeps it until you revoke it.

For an [AI agent](ai-agents.md), it also prints the entry to paste where the
agent's program adds an MCP server.

`mindstream token list` shows the tokens of all vaults with when each was made,
last used and when it expires. `mindstream token revoke <id>` ends one at once.

## Settings

`settings list` prints every setting with its value. Change one with
`settings set`, or take it back to its default with `settings unset`:

```sh
mindstream --vault Agent settings set account.syncInterval 5m
```

Settings that belong to the device, such as `language.code`, count for all
vaults on it.
