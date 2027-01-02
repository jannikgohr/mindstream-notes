# Sync and sharing

Mindstream Notes works without an account. Connect a vault to a Mindstream
server to sync it between your devices, share folders and edit notes together
live. Hosted sync is not available yet, so you need a server: your own, set up
with the [self-hosting quick start](self-hosting.md), or one someone runs for
you.

The app encrypts your notes with a key made from your password before they
leave the device. The server can't read them, and it can't reset your password.

## Connecting a vault

In **Settings → Account & Sync → Server**, choose **Self-hosted**. In the
first step of setup the same choice is **Your own server**. Enter the server's
address as the **Server URL** and use **Check URL** to see that it answers.
Then sign in, or choose **Create an account**.

A new account needs a username, an email address and a password, entered
twice. A server that takes new accounts by invitation also asks for a signup
code, which its administrator gives you. An invite link to a shared folder
works in that field too, if whoever made it allowed new accounts.

The connection belongs to the vault you set it up in. Another vault on the
same device can use another account, another server, or none.

### The web app

A server can host the web app, which connects to that server only, so there
is no address to enter. Choose **Self-hosted** and sign in. **Remember on this
device** keeps you signed in in this browser. Untick it on a computer you
share, and you stay signed in until you close or reload the tab.

The web app does less than the installed app:

- It syncs only while one of its tabs is open. It sees changes from other
  devices at its next scheduled sync or **Sync now**, not straight away.
- Its **Security** section only points to the installed app. Two-factor
  sign-in, backup codes, changing your password, a new recovery key, your key
  digits and the device list need the installed app. **Forgot your password?** works in both.
- It skips items sync can't read without marking them, so recovering one needs
  the installed app.

## Your recovery key

After you create an account, the app shows your recovery key once. Copy it,
save it as a file or write it down, and keep it where only you can reach it.
With it, and your authenticator code if you use one, anyone can set a new
password for the account. It is the only way back in if you forget your
password.

To use it, choose **Forgot your password?** on the sign-in form and enter the
key. If the account has two-factor sign-in, it also asks for a code from your
authenticator or a backup code. You set a new password, every device is signed
out, and you get a new recovery key.

**Settings → Account & Sync → Security → Create a new recovery key** makes a
new one at any time. It asks for your password, and the old key stops working.

Without your password and your recovery key, devices that are still signed in
keep working, but they can't set a new password and no other device can sign
in. Once the last one is signed out, nobody can read the notes on the server
again. Before that, [back up](backup-and-restore.md) the vault on a device that
is still signed in and restore the backup in a vault signed in to a new
account. The notes upload to the new account.

## Two-factor sign-in

Under **Security**, choose **Set up an authenticator**. Enter your password,
scan the QR code with an authenticator app or type in the secret, and enter
the code the app shows. Turning it on signs every other device out.

You also get ten single-use backup codes for when your authenticator is out of
reach. Keep them somewhere other than your phone. **New backup codes** replaces
them, and the old ones stop working.

If you lose both the authenticator and the backup codes and no device is
signed in any more, ask the server's administrator to reset two-factor sign-in
for your account.

## Devices

**Security** lists every device signed in to the account, with when it signed
in and when it was last used. Sign out one of them, or choose **Sign out all
other devices**. A device you sign out keeps its notes and has to sign in
again to sync.

**Change password** under **Security** asks for your current password, and a
code if you use two-factor sign-in. Changing your password or turning on an
authenticator also signs every other device out. If somebody else knew the old
password, [create a new recovery key](#your-recovery-key) as well. The server
signs out a device nobody has used for 90 days, unless its administrator
changed that.

## How sync works

While **Enable sync** is on, under **Settings → Account & Sync → Sync**, the
app syncs on its own. **Sync frequency** sets how often it checks with the
server: **Live** (every 30 seconds, the default), **Every minute**, **Every 5
minutes**, **Every 15 minutes** or **Manual only**. Unless it is **Manual
only**, the server also tells the installed app when another device changed
something, and the app syncs straight away. The
app also looks for news when you come back to it, or when the network does,
except on **Manual only**. **Sync now** syncs at any time.

On **Live**, the app also sends your own changes a few seconds after you
pause, and about every ten seconds while you keep going. On the slower
settings a change waits for the next check.

You can keep writing offline. Changes wait on the device and go out at the
next sync. When something is wrong, see [when sync has a
problem](#when-sync-has-a-problem).

When two devices change the same note, edits to its content merge. Renames,
moves, deletes and version history follow the rules in
[known limitations](known-limitations.md#sync-and-sharing). On a Kanban board
this goes for a single card, too: what both typed in its description stays, as
do the labels and people each added or took off. If both change its title,
priority, progress, deadline or linked note, the card keeps one of the two.

A server can set storage limits for an account. In a shared folder, the
owner's limits count. Changes that would go past a limit stay on the device, a
notification names the limit, and the app sends them once there is room. A note
or attachment larger than the limit for one item stays on the device, and your
other changes still sync.

A newer version of the app can upgrade your notes or a shared folder to a
format older versions can't read. A device with an older version then stops
syncing that vault or folder, keeps its changes, and asks you to update. Only
a shared folder's owner upgrades it. Until the owner has updated, a member
with a newer app sees the folder's changes, but their own changes wait on the
device, and a notification says so.

0.5.2 is such a version. Once one of your devices with 0.5.2 has synced, your
devices on 0.5.0 or 0.5.1 stop syncing your notes and the folders you share
until you update them. Folders others share with you follow their owner's
version: while the owner still uses 0.5.0 or 0.5.1, your changes there wait
until they update.

A newer version of the app can also make a note in a shape your version
can't edit. Such a note opens read-only with a notice asking you to update.
You can still rename, move, tag or trash it. If you had unsaved or unsynced
changes to a note when it changed, they're kept in a note next to it, named
`<title> (conflict, …)`.

### How long trash is kept

**Settings → Data → Trash retention** applies to your whole account. Change it
on one device and every device shows the new value after its next sync. A new
account keeps trash for 30 days.

A device deletes old trash only after a sync has told it how long to keep it.
One that is offline, or whose clock is more than a day off, deletes nothing. If
two devices change the setting before they sync, the longer time stays.

In an account from before 0.5.2 nobody has chosen a value. A device where you
changed the setting passes it on to the account. Otherwise the first device
that finds older trash asks you, once for the account, and until you answer
nothing is deleted.

While you're signed out, a vault that has synced with an account deletes no old
trash. It goes on after you sign in again. You can still empty the trash
yourself. A vault that never had an account goes by the device's own setting.

### When sync has a problem

A notification says what is wrong and has a button for what you can do about
it. You hear at once when the server can't be reached, has signed the device
out or takes nothing more. A sync on the schedule that fails for another
reason is tried again first, and you hear of it when it fails twice in a row.

While a problem lasts, it stays marked, also after you dismiss the
notification:

- A dot on the settings button and a sign on **Account & Sync** stand for a
  problem of your account. The page lists it. Being offline is listed there
  too, but has no dot.
- A sign on a shared folder means that changes to it wait on this device, for
  example because its owner's storage is full. Click it to read why.

To report a problem, use **Copy details** next to the error. It copies the
message, the app version, the time and the error behind it, and leaves out
passwords, keys and note text. The installed app on a computer also keeps a
log. **Settings → About → Open log folder** shows it. A log can contain names
of your notes, so read it before you pass it on.

### Items sync can't read

Sometimes the server holds an item this app can't read, for example one
damaged on the server or written by a broken app. Sync sets it aside and syncs
everything else. A notification lists every such item. In the installed app,
the file tree marks the item with a warning sign, or the nearest folder you
can see while the item is out of sight.

**Recover from history** finds the newest version on the server that the app
can read and shows its name and date. **Restore this version** puts it back
for every device. Anyone who can edit where the item is can do this.

Your device keeps what it already had of the item. An edit you make to it
syncs as usual and replaces the unreadable version. More rules are in
[known limitations](known-limitations.md#an-item-sync-cant-read-is-set-aside).

## Editing together live

When a note is open on more than one device, or by more than one person, each
edit appears on the other screens as it is made. This works for Markdown
notes, drawing canvases, handwritten notes, PDFs and Kanban boards, once the
note has synced. Typst documents sync but are not edited live. A Wi-Fi icon
next to the note's save status shows **Live editing connected** while it
works. Crossed out, it shows **Live editing disconnected — reconnecting**.
Kanban boards don't show the icon.

Restoring an earlier version replaces the note for everyone editing it, and
for some kinds the app doesn't ask first. See
[known limitations](known-limitations.md#restoring-while-others-edit-keeps-their-unseen-changes).

## Sharing a folder

Right-click a folder, or use its **More actions** button on a phone, and
choose **Sharing → Share folder…**. Or choose **New shared folder** under
**Shared**. Enter one or more usernames, separated by commas, and choose what
they may do:

| Access   | Lets them                                                          |
| -------- | ------------------------------------------------------------------ |
| Can view | Read the folder's notes                                            |
| Can edit | Read, change and add notes                                         |
| Admin    | Edit, and invite people, change their access and make invite links |

A folder inside a shared folder can't be shared on its own. Share the outer
folder, or move the folder out of it first.

Each person gets a notification and can accept or decline. A folder they
accept appears under **Shared** on their devices. Every note in it syncs to
everyone in it, attachments included. Favourites stay your own. A note you mark
appears only in your **Favourites**, on all your devices, and you can mark
notes in a folder you can only view.

Sharing a folder shares the notes in its trash too, and the dialog says how
many. Everyone in the folder sees its trash, but only the owner's devices
empty it. **Empty trash** and the automatic cleanup on a member's device leave
it alone. How long that trash stays is the owner's setting.

**Sharing → Manage access…** lists everyone with access. Change someone's
access there, or remove them, which takes the folder off their devices. After
lowering the access of someone who joined by an invite link, remove that link
as well. Someone you removed can't rejoin by any invite link, not even a new
one, until you invite them by username. If the folder has invite links left,
the app asks whether to revoke them. Anyone holding one can still join,
including the person you removed, with another account.

**Stop sharing…** removes everyone at once, and you keep the folder. It syncs
first, so it needs the server. What the others wrote reaches you before they
lose access. If it fails, the folder stays shared and you can try again.

Someone you shared with can choose **Leave shared folder…**. The app sends
their changes first. If some can't be sent, it says how many notes are
affected, and leaving discards those changes. Leaving needs the server. Without
a connection nothing changes.

On a device where nobody was asked, unsynced changes go to the trash. That is
so on someone's other devices when they leave, and on all of them when they
are removed, sharing stops or the folder is deleted. The copy is named
`<title> (unsynced, from <folder>)`, and a notice says how many notes there
are. The time until the trash is emptied starts when the device puts them
there. A note they had just moved into the folder, and that had not synced
since, goes back to **Home** instead.

When someone is changed from **Can edit** to **Can view**, their unsynced
changes stay as such copies at the top of **Home**, and the folder shows the
shared version again.

### Invite links

To invite people without knowing their usernames, choose **Invite with a
link** in the share dialog, or open **Manage access…**. Pick **Can view** or
**Can edit**, how many people may use the link (1, 5 or 25) and how long it
lasts (1, 7 or 30 days), then choose **Create link**. Copy the link straight
away, because the app can't show it again. The list shows how often each link
was used and until when it works, and **Remove link** ends it early. A link
also stops working when the person who made it is no longer an admin of the
folder.

On a server that takes new accounts by invitation, tick **Let it create an
account on this server for someone who has none** before you create the link.
Someone without an account can then paste the link where the app asks for a
signup code.

To join, choose **Join shared folder…**. It is the link button under
**Shared**, and it is also in the menu when you right-click an empty spot in
the file tree. Opened in a browser, the link shows a page with **Open in
Mindstream Notes**, **Open in the web app** where the server hosts one, and
how to paste the link in by hand.

### Checking who you share with

The app remembers the key it first sees for each person you share with. An
account's key only changes when the account is created again. If someone's key
is not the one the app knows, it warns you and sends nothing. Sharing with
them shows **Key now** and **Key before**, and an invitation from them says
the key changed.

Ask the person to read you the digits under **Security → Your key**, over a
channel you trust, such as a phone call or in person. If they match **Key
now**, choose **Share with the new key**, or **Accept anyway** for an
invitation.

### Web embeds in drawings

A drawing canvas can embed web pages, such as a Figma file or a Vimeo video.
In a shared folder, anyone who can edit a drawing chooses what its embeds show,
and such a drawing or a copied embed can end up among your own. So in every
drawing, shared or not, embeds only load from YouTube, Vimeo, Figma, StackBlitz
and a few other well-known sites. An embed from another site shows its address
and a button to allow that site. You allow a site once for each vault on a
device, and it then loads in every drawing there.
**Settings → Editor → Drawing canvas → Allowed embed sites** lists the
sites you allowed and removes them. YouTube videos don't play inside drawings
on Linux and macOS. See
[known limitations](known-limitations.md#youtube-videos-dont-play-inside-drawings-on-linux-and-macos).
