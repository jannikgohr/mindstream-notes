# LanguageTool

This plugin sends your note text to a LanguageTool server and marks what the
app's dictionary can't judge: agreement, punctuation, word order and style. By
default it also takes over spelling. LanguageTool weighs the whole sentence,
so its suggestions are usually better than the dictionary's.

It works in the desktop and Android apps. In the web app your browser checks
spelling, and the LanguageTool browser extension works there instead.

It checks nothing unless **Check spelling** is on under
**Settings → Language → Spelling** and at least one language is selected in
**Languages** there. Turning **Check spelling** off stops grammar and style
marks too.

## Before you turn it on

**Your note text goes to the server you set, on every check.** Nothing is sent
until you enter a **Server URL**. If you don't want a third party to read your
notes, run your own server.

## Running your own server

The `erikvl87/languagetool` Docker image runs without any configuration:

```bash
docker run -d --rm -p 8081:8010 erikvl87/languagetool
```

Turn the plugin on, then in **Settings → Plugins → LanguageTool → Server** set
**Server URL** to `http://localhost:8081` and leave **Account e-mail** and
**API key** empty.

The image comes without n-gram data, which catches mix-ups between real words
such as `there` and `their`. Adding it improves results a lot and takes several
gigabytes of disk. The image's documentation says how.

**Check** under **Text checkers** confirms that the server answers, that it is
LanguageTool, and that the account e-mail and API key work if you entered
them. Selected languages the server lacks appear after
**Not offered by this server:**. It doesn't test how thorough the server is,
so a server without n-grams passes.

## Using the hosted API

Set **Server URL** to `https://api.languagetoolplus.com` and enter the
**Account e-mail** and **API key** of your LanguageTool account. The API needs
both.

LanguageTool then processes your note text under its own privacy policy. The
free tier is rate-limited. When a check hits the limit, the app drops that
check's results and the dictionary takes over spelling until the next one
succeeds.

## Settings

These are in **Settings → Plugins → LanguageTool → Server**.

| Setting                | What it does                                                                    |
| ---------------------- | ------------------------------------------------------------------------------- |
| **Check spelling too** | On by default. Turn it off to keep spelling with the app's dictionary.          |
| **Server URL**         | The server's address. Empty means nothing is checked. `/v2` at the end is fine. |
| **Account e-mail**     | Hosted API only.                                                                |
| **API key**            | Hosted API only.                                                                |

All four apply to this device only and don't sync. The desktop and Android
apps encrypt the API key with a key from the system keystore, so on Linux
saving it needs a Secret Service provider such as GNOME Keyring or KeePassXC.
Backups leave the key out, so enter it again after restoring one.

## What you will see

Red wavy lines mark spelling, amber wavy lines grammar, and blue dotted lines
style. Right-click a marked word, or long-press it on a phone, for
LanguageTool's suggestions in its own order.

Words in your **Personal dictionary** are never marked as misspelled.

With one language selected in **Languages**, the app tells the server which
language you write in. With several, the server detects the language of each
part of the note, choosing among the ones you selected.

## When the server is slow or unreachable

Only one checker marks spelling at a time. While LanguageTool checks spelling,
the app's dictionary waits a few seconds for its answer, then marks spelling
itself until LanguageTool replies.

If the server can't be reached, or one part of a long note fails, the app drops
the results of that check. The dictionary keeps checking spelling, grammar and
style marks stop until the server is back, and **Text checkers** shows
**Failing** with the error.
