# The command line program

`mindstream` opens a vault without the app's windows. Use it to keep a vault in
sync on a machine nobody sits at, or to set vaults up from a script. It works
on the same vaults as the app on that machine.

The download is for Linux. Take the file starting with `mindstream-cli` from the
[latest release](https://github.com/jannikgohr/mindstream-notes/releases/latest),
unpack it and put `mindstream` where your shell finds it. On macOS and Windows,
build it in a checkout with `cargo build --release -p mindstream-cli` in
`src-tauri`.
`mindstream help` lists every command, and `--json` prints any answer as JSON.

One process at a time can have a vault open. While the app has it open, close
that vault in the app first, and the other way round.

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

## Settings

`settings list` prints every setting with its value. Change one with
`settings set`, or take it back to its default with `settings unset`:

```sh
mindstream --vault Agent settings set account.syncInterval 5m
```

Settings that belong to the device, such as `language.code`, count for all
vaults on it.
