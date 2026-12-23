# Journal

**Journal** in the sidebar shows a month calendar. On a phone, the calendar
button above your notes opens it.

- A dot marks a day with a daily note. Grey dots, up to three, count the other
  notes created or last edited that day.
- Click a day to list its notes under the calendar: its daily note first, then
  up to 100 others, most recently edited first. A note edited that day but
  created on another says **Edited**.
- Double-click a day, or use **Create daily note** at the top or under the
  calendar, to open the selected day's daily note. If it doesn't exist yet,
  Journal creates it.
- **Jump to today** goes back to today.
- **Open today's note** in the command palette opens or creates today's daily
  note. Give it a shortcut under **Settings → Hotkeys**.

Only a note's last edit is known, so an edited note leaves the day of its
earlier edit.

## Which note is the daily note

Journal marks each daily note it creates with its day. The note stays that
day's daily note when you rename it, move it or change the settings, and it
shows only on its own day. A note you made yourself is an ordinary note, even
if its name is a date, and so is a daily note made in Mindstream 0.4 or
earlier.

If two notes have the same day, because two devices each made one while
offline, the one created first is the daily note. A daily note in the trash
doesn't count, so opening its day makes a new one. Notes in a folder someone
shared with you are never daily notes.

## Settings

These are in **Settings → Plugins → Journal**, under **Daily notes**.

- **Daily notes folder**: where new daily notes go. Without one, they go in
  the vault root. If you pick a folder someone shared with you, creating a
  daily note fails.
- **Path format**: how a new daily note is named, and which folders it goes
  in. The default is `YYYY-MM-DD`. See **Path format** below.
- **Template**: a note copied into each new daily note. The Templates plugin
  fills its placeholders, and date placeholders such as `{{date}}` use the
  daily note's day. The daily note also gets the template's tags, except the
  Templates plugin's **Template tag**. With the Templates plugin disabled, the
  template in the trash, or the plugin for the template's kind of note
  disabled, a new daily note starts blank.

## Path format

Write the path format with the tokens below. For the daily note of 8 December
2026, `YYYY-MM-DD` gives `2026-12-08` and `dddd, D MMMM YYYY` gives
`Tuesday, 8 December 2026`.

| Token  | Gives                        | Example             |
| ------ | ---------------------------- | ------------------- |
| `YYYY` | year                         | 2026                |
| `YY`   | year, two digits             | 26                  |
| `MMMM` | month name                   | December            |
| `MMM`  | month name, short            | Dec                 |
| `MM`   | month, two digits            | 12                  |
| `M`    | month                        | 12                  |
| `DD`   | day of the month, two digits | 08                  |
| `D`    | day of the month             | 8                   |
| `dddd` | weekday                      | Tuesday             |
| `ddd`  | weekday, short               | Tue                 |
| `[…]`  | the text inside, as it is    | `[Week]` gives Week |

Token letters turn into a date or time anywhere in the format, even inside a
word: `Daily` becomes `8pmily`. Put words in brackets, as in
`[Daily] YYYY-MM-DD`. Other characters stay as they are. Month and weekday
names follow the app's language, German or English.

The time tokens from the Templates plugin's **Placeholders** page also work,
but a daily note is named at 12:00 on its day, so they always give noon.

Each `/` starts a folder inside the daily notes folder, and the last part names
the note. `YYYY/MM-MMM/YYYY-MM-DD` files the note for 8 December 2026 as
`2026` › `12-Dec` › `2026-12-08`, making the folders it needs or using ones that
already have the name. To put a slash in a name, write it in brackets: `[/]`.

Changing the format leaves the daily notes you already have where they are.

## Removing it

Disable this plugin to remove Journal from the sidebar. Your daily notes stay.
