# Journal

**Journal** in the sidebar shows a month calendar. A dot marks a day with a
daily note; grey dots count the other notes created or last edited that day,
which are listed under the calendar for the selected day: up to 100, most
recently edited first. A note listed on a day it was edited but not created
says **Edited**. Only a note's last edit is known, so a note leaves the day of
an earlier edit.

A daily note shows only on its own day, even when it was written on another.
Journal marks each daily note it creates with its day, so a daily note stays
one when you rename it, move it or change the settings. A note you made
yourself, or one from before Journal marked them, is an ordinary note. If two
notes are marked with the same day (two devices made one while offline), the
one created first is the daily note. Daily notes in a folder someone else
shared with you don't count. The calendar recognises daily notes for the days
it shows; one for a day further away lists as an ordinary note on the day it
was written.

Click a day to show its notes, or **Jump to today** to go back to today.
Double-click a day, or use **Create daily note** at the top or under the
calendar, to open the selected day's daily note; if it doesn't exist yet, it's
created. **Open today's note** does the same for today from the command palette
and can be given a shortcut.

## Settings

- **Daily notes folder**: where new daily notes are created. Without one they
  go in the vault root.
- **Path format**: how a new daily note is named, and where it goes. See
  **Path format** below.
- **Template**: a note to copy into each new daily note. Its placeholders are
  filled by the Templates plugin, and date placeholders such as `{{date}}` use
  the daily note's day. The daily note gets the template's tags, except the
  Templates plugin's template tag. The Templates plugin has to be enabled;
  without it a new daily note starts blank.

## Path format

The path format is written with the tokens below. `YYYY-MM-DD` names the
daily note for 8 December 2026 `2026-12-08`, and `dddd, D MMMM YYYY` names it
`Tuesday, 8 December 2026`.

| Token  | Gives                           | Example  |
| ------ | ------------------------------- | -------- |
| `YYYY` | year                            | 2026     |
| `YY`   | year, two digits                | 26       |
| `MMMM` | month name                      | December |
| `MMM`  | month name, short               | Dec      |
| `MM`   | month, two digits               | 03       |
| `M`    | month                           | 3        |
| `DD`   | day of the month, two digits    | 08       |
| `D`    | day of the month                | 8        |
| `dddd` | weekday                         | Tuesday  |
| `ddd`  | weekday, short                  | Tue      |
| `HH`   | hour, 24-hour clock, two digits | 09       |
| `H`    | hour, 24-hour clock             | 9        |
| `hh`   | hour, 12-hour clock, two digits | 09       |
| `h`    | hour, 12-hour clock             | 9        |
| `mm`   | minute, two digits              | 05       |
| `m`    | minute                          | 5        |
| `ss`   | second, two digits              | 07       |
| `s`    | second                          | 7        |
| `A`    | AM or PM                        | AM       |
| `a`    | am or pm                        | am       |
| `[…]`  | the text inside, as it is       | `[Week]` |

Month and weekday names follow the app's language: German or English. A
daily note is named at about noon of its day, so the time tokens are of
little use here.

Each `/` starts a folder inside the daily notes folder, or the vault root
without one, and the last part names the note. `YYYY/MM-MMM/YYYY-MM-DD` files
the note for 8 December 2026 as `2026` › `12-Dec` › `2026-12-08`, making the
folders it needs. A folder that already has the name is used. To put a slash
in a name, write it inside brackets: `[/]`. Changing the format leaves the
daily notes you already have where they are.

## Removing it

Disable this plugin to remove Journal from the sidebar. Your daily notes stay.
