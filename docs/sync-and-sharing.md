# Sync and sharing

Mindstream Notes works without an account. Connect a vault to a Mindstream
server and you can sync it between your devices, share folders with other
people and edit notes together live.

The app encrypts your notes with a key made from your password before they
leave the device. The server stores them without being able to read them, and
it cannot reset your password.

Hosted sync is not available yet, so you need a server: your own, set up with
the [self-hosting quick start](self-hosting.md), or one someone runs for you.

## Connecting a vault

Open **Settings → Account & Sync**, or the first step of setup, and choose
**Self-hosted**. Enter the server's address as the **Server URL** and use
**Check URL** to see that it answers. Then sign in, or choose **Create an
account**.

A new account needs a username, an email address and a password, entered
twice. A server that takes new accounts by invitation also asks for a signup
code, which its administrator gives you. An invite link to a shared folder
works in that field too, if the person who made it allowed new accounts.

The connection belongs to the vault you set it up in. Another vault on the
same device can use another account, another server, or none.

The web app a server hosts connects to that server, so there is no address to
enter. Choose **Self-hosted** and sign in. **Remember on this device** keeps
you signed in in this browser; untick it on a computer you share, and you stay
signed in until you close or reload the tab.

The web app syncs only while one of its tabs is open, and it learns of changes
from other devices at its next scheduled sync or **Sync now**, not straight
away. It has no **Security** section, so set up two-factor sign-in, make backup
codes, change your password or recovery key, see your key digits and sign out
devices in the installed app. **Forgot your password?** works in the web app.
It also skips items sync cannot read without marking them, so recovering one
needs the installed app too.

## Your recovery key

After you create an account, the app shows your recovery key once. Copy it,
save it as a file or write it down, and keep it where only you can reach it. It
is the only way back into the account if you forget your password.

To use it, choose **Forgot your password?** on the sign-in form and enter the
key. You set a new password, every device is signed out, and you get a new
recovery key.

Under **Settings → Account & Sync → Security** you can make a new recovery key
at any time. The new key replaces the old one, which stops working. Without a
recovery key and without a device that is still signed in, a forgotten
password means nobody can read the notes on the server again.

## Two-factor sign-in

Under **Security**, choose **Set up an authenticator**. Enter your password,
scan the QR code with an authenticator app (or type in the secret), and enter
the code the app shows. Turning it on signs every other device out.

You also get single-use backup codes for when your authenticator is out of
reach. Keep them somewhere other than your phone. **New backup codes** replaces
them, and the old ones stop working.

If you lose both the authenticator and the backup codes and no device is
signed in any more, ask the server's administrator to reset two-factor sign-in
for your account.

## Devices

**Security** also lists every device signed in to the account, with when it
signed in and was last used. Sign out one of them, or all others at once. A
device you sign out keeps its notes and has to sign in again to sync.

Changing your password, or turning on an authenticator, signs every other
device out. A device that has not been used for a long time is signed out by
the server, after 90 days unless its administrator changed that.

## How sync works

Sync runs on its own while **Enable sync** is on. **Sync frequency** sets how
often the app checks with the server: **Live** (every 30 seconds, the default),
every minute, every 5 or 15 minutes, or **Manual only**. While sync runs on a
schedule, the server also tells the installed app when something changed on
another device, and the app syncs straight away. **Sync now** syncs at any time.

You can keep writing without a connection. Changes wait on the device and go
out at the next sync, and a notification says when the server cannot be
reached or has signed the device out.

When two devices change the same note, edits to its content merge. Renames,
moves and deletes, and version history, follow the rules in
[known limitations](known-limitations.md#sync-and-sharing).

Now and then the server holds an item this app cannot read: one written by a
broken app, say, or damaged on the server. Sync sets it aside and syncs
everything else. In the installed app, the file tree marks it with a warning sign, on the item
itself or, while the item is out of sight, on the nearest folder you can see.
A notification lists every such item. **Recover from history** finds the
newest version on the server that the app can read, shows its name and date,
and on your word puts it back for every device. It is there for anyone who can
edit where the item is. What your device already had of the item stays as it
was, and an edit you make to it syncs as usual and replaces the unreadable
version.

A server can set storage limits for an account. Changes that would go past a
limit stay on the device, a notification names the limit, and the app sends
them once there is room.

A newer version of the app may upgrade your notes or a shared folder to a
format older versions cannot read. A device with an older version then stops
syncing that space only, keeps its changes, and asks you to update the app.
Only a shared folder's owner can upgrade it. Until they have updated, a member
with a newer app sees the folder's changes but its own wait on the device, and
a notification says so.

## Editing together live

When a note is open on more than one device, or by more than one person, each
edit appears on the other screens as it is made. On the desktop, a Wi-Fi icon
next to the note's save status shows **Live editing connected** while that
works. It works for Markdown notes, drawing canvases, handwritten notes, PDFs
and Kanban boards, once the note has synced. Typst documents sync like any
other note but are not edited live.

Restoring an earlier version replaces the note for everyone editing it. For
Markdown notes and PDFs the app asks first when other people are in the note.
For the other kinds it does not ask yet, see
[known limitations](known-limitations.md#restoring-while-others-edit-keeps-their-unseen-changes--known-limitation).

## Sharing a folder

Right-click a folder and choose **Sharing → Share folder…**. Enter one or more
usernames, separated by commas, and choose what they may do:

| Access   | Lets them                                                          |
| -------- | ------------------------------------------------------------------ |
| Can view | Read the folder's notes                                            |
| Can edit | Read, change and add notes                                         |
| Admin    | Edit, and invite people, change their access and make invite links |

Each person gets a notification and can accept or decline. A folder they
accept appears under **Shared** on their devices. A note inside a shared folder
syncs to everyone in it, attachments included. Favourites stay your own: a note
you mark appears in your **Favourites** only, on all your devices, and you can
mark notes in a folder you may only view.

Notes in the trash stay in their folder, so sharing a folder shares the ones in
its trash too, and the dialog says how many. Everyone in the folder sees what
is in its trash. Only you, as the owner, empty it: **Empty trash** and the
automatic cleanup on someone else's device leave your folder's trash alone.

**Sharing → Manage access…** lists everyone with access. Change someone's access
there, or remove them, which takes the folder off their devices. Someone you
removed cannot come back by a link, not even a new one, until you invite them.
If the folder has invite links that can still be used, the app then asks whether
to remove those too. Anyone holding one can still use it, and that includes the
person you removed if they have another account.
**Stop sharing…** does that for everyone at once, and you keep the folder. It
syncs first, so it needs the server: what the others wrote reaches you before
they lose access.
Someone you shared with can choose **Leave shared folder…**.

When a folder is taken off a device, notes there with changes that had not
synced yet are not deleted with it. They stay as that person's own notes at the
top of **Home**, named `<title> (unsynced, from <folder>)`. Leaving a folder
yourself removes everything in it.

### Invite links

To invite people without knowing their usernames, open **Manage access…** and
create an invite link. Choose whether it gives **Can view** or **Can edit**, how
many people may use it (1, 5 or 25) and how long it lasts (1, 7 or 30 days).
Copy the link straight away, because the app cannot show it again. The list
shows how often each link was used, until when it works, and lets you remove
it.

On a server that takes new accounts by invitation, a link can also let someone
without an account create one on that server. Tick the box for that before you
create the link.

Whoever gets the link joins by right-clicking an empty spot in the file tree,
for example under **Shared**, and choosing **Join shared folder…**. Opened in a
browser, the link shows a page that opens it in the app, or in the web app
where the server hosts one, and says how to paste it in by hand. The part of
the link that opens the folder never reaches the server.

### Checking who you share with

Your account has a key, shown as digits under **Security**. People you share
with can compare those digits with what their app shows for you, over a separate
channel they trust, such as a phone call or in person. Matching digits confirms
that the app has your key rather than a substituted one. To check who has access
to a folder, open **Manage access…**.

An account's key only changes when the account is created again. If someone's
key is not the one you shared with before, the app warns you and sends nothing.
Compare the digits with that person, then choose **Share with the new key** if
they match.

### Web embeds in shared drawings

A drawing canvas can embed web pages, such as a Figma file or a Vimeo video.
In a drawing of your own, any https page loads. In a shared folder, anyone who
can edit a drawing chooses what its embeds show, so there they only load from
YouTube, Vimeo, Figma, StackBlitz and a few other well-known sites. An embed
from any other site shows its address and a button to allow that site instead. Allowing
a site applies to every shared drawing in the vault. The sites you allowed are
listed under **Settings → Editor → Drawing canvas**, where you can remove them.
YouTube videos don't play inside drawings on Linux and macOS, see
[known limitations](known-limitations.md#youtube-videos-dont-play-inside-drawings-on-linux-and-macos--known-limitation).
