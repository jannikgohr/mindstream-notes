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

Click a day, or **Today**, to open that day's daily note. If it doesn't exist
yet, it's created. **Open today's note** does the same from the command palette
and can be given a shortcut.

## Settings

- **Daily notes folder**: where new daily notes are created. Without one they
  go in the vault root.
- **Path format**: how a new daily note is named, such as `YYYY-MM-DD` or
  `dddd, D MMMM YYYY`. Each `/` starts a folder inside the daily notes folder:
  `YYYY/MM-MMM/YYYY-MM-DD` creates `2026/12-Dec/2026-12-08`, making the
  folders it needs. To put a slash in a name, write it as `[/]`. Changing the
  format leaves the daily notes you already have where they are.
- **Template**: a note to copy into each new daily note. Its placeholders are
  filled by the Templates plugin, and date placeholders such as `{{date}}` use
  the daily note's day. The daily note gets the template's tags, except the
  Templates plugin's template tag.

## Removing it

Disable this plugin to remove Journal from the sidebar. Your daily notes stay.
