# Placeholders

Write a placeholder in double braces in a template's title or body. Making a
note fills it in. In a Kanban board, a drawing, a handwritten note or a PDF,
only the title can have placeholders.

| Placeholder    | Gives                             | Example            |
| -------------- | --------------------------------- | ------------------ |
| `{{date}}`     | today's date                      | `2026-12-08`       |
| `{{time}}`     | the time now                      | `14:05`            |
| `{{datetime}}` | date and time                     | `2026-12-08 14:05` |
| `{{now}}`      | the same as `{{datetime}}`        | `2026-12-08 14:05` |
| `{{title}}`    | the new note's title, in the body | `Weekly review`    |
| `{{uuid}}`     | a new random ID each time         |                    |

With **Insert … into note**, `{{title}}` gives the template's own title. Any
other name gives nothing, and a `{{` without its `}}` stays as written.

## Dates

Add or subtract time with a number and a unit right after the name:
`{{date+7d}}` is a week from today, `{{date-1M}}` a month ago. Combine them, as
in `{{date+1M-1d}}`. The units are `y` (year), `M` (month), `w` (week), `d`
(day), `h` (hour), `m` (minute) and `s` (second).

Choose the format after a colon: `{{date:dddd, D MMMM YYYY}}` gives
`Tuesday, 8 December 2026`, and `{{date+1d:dddd}}` the name of tomorrow.

| Token  | Gives                           | Example             |
| ------ | ------------------------------- | ------------------- |
| `YYYY` | year                            | 2026                |
| `YY`   | year, two digits                | 26                  |
| `MMMM` | month name                      | December            |
| `MMM`  | month name, short               | Dec                 |
| `MM`   | month, two digits               | 12                  |
| `M`    | month                           | 12                  |
| `DD`   | day of the month, two digits    | 08                  |
| `D`    | day of the month                | 8                   |
| `dddd` | weekday                         | Tuesday             |
| `ddd`  | weekday, short                  | Tue                 |
| `HH`   | hour, 24-hour clock, two digits | 14                  |
| `H`    | hour, 24-hour clock             | 14                  |
| `hh`   | hour, 12-hour clock, two digits | 02                  |
| `h`    | hour, 12-hour clock             | 2                   |
| `mm`   | minute, two digits              | 05                  |
| `m`    | minute                          | 5                   |
| `ss`   | second, two digits              | 07                  |
| `s`    | second                          | 7                   |
| `A`    | AM or PM                        | PM                  |
| `a`    | am or pm                        | pm                  |
| `[…]`  | the text inside, as it is       | `[Week]` gives Week |

Month and weekday names follow the app's language, German or English. Any
other character is kept as it is.

In a daily note from Journal, dates count from the note's day at the current
time, so `{{date+1d}}` in Monday's note is Tuesday.

## Filters

Add a filter after `|` to change the text, as in `{{title|slug}}`. Chain them
with more `|`.

| Filter       | Does                                                       | `Café notes` gives |
| ------------ | ---------------------------------------------------------- | ------------------ |
| `upper`      | capital letters                                            | `CAFé NOTES`       |
| `lower`      | small letters                                              | `café notes`       |
| `capitalize` | a capital first letter                                     | `Café notes`       |
| `trim`       | removes spaces at the start and end                        | `Café notes`       |
| `slug`       | lowercase letters and digits joined by `-`, for file names | `caf-notes`        |

`upper`, `lower`, `capitalize` and `slug` only know the letters A to Z, so
accented letters stay as they are or, in `slug`, drop out.
