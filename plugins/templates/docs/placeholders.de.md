# Platzhalter

Schreibe einen Platzhalter in doppelten geschweiften Klammern in Titel oder
Inhalt einer Vorlage. Beim Anlegen einer Notiz wird er ausgefüllt. In einem
Kanban-Board, einer Zeichnung, einer handschriftlichen Notiz oder einem PDF
kann nur der Titel Platzhalter haben.

| Platzhalter    | Ergibt                               | Beispiel           |
| -------------- | ------------------------------------ | ------------------ |
| `{{date}}`     | das heutige Datum                    | `2026-12-08`       |
| `{{time}}`     | die aktuelle Uhrzeit                 | `14:05`            |
| `{{datetime}}` | Datum und Uhrzeit                    | `2026-12-08 14:05` |
| `{{now}}`      | dasselbe wie `{{datetime}}`          | `2026-12-08 14:05` |
| `{{title}}`    | den Titel der neuen Notiz, im Inhalt | `Wochenrückblick`  |
| `{{uuid}}`     | jedes Mal eine neue zufällige ID     |                    |

Mit **… in Notiz einfügen** ergibt `{{title}}` den Titel der Vorlage selbst.
Jeder andere Name ergibt nichts, und ein `{{` ohne sein `}}` bleibt stehen, wie
es ist.

## Datum

Rechne Zeit dazu oder ab, mit einer Zahl und einer Einheit direkt nach dem
Namen: `{{date+7d}}` ist heute in einer Woche, `{{date-1M}}` vor einem Monat.
Du kannst sie kombinieren, etwa `{{date+1M-1d}}`. Die Einheiten sind `y`
(Jahr), `M` (Monat), `w` (Woche), `d` (Tag), `h` (Stunde), `m` (Minute) und
`s` (Sekunde).

Das Format wählst du nach einem Doppelpunkt: `{{date:dddd, D. MMMM YYYY}}`
ergibt `Dienstag, 8. Dezember 2026`, und `{{date+1d:dddd}}` den Namen des
morgigen Tages.

| Kürzel | Ergibt                                 | Beispiel               |
| ------ | -------------------------------------- | ---------------------- |
| `YYYY` | Jahr                                   | 2026                   |
| `YY`   | Jahr, zweistellig                      | 26                     |
| `MMMM` | Monatsname                             | Dezember               |
| `MMM`  | Monatsname, kurz                       | Dez                    |
| `MM`   | Monat, zweistellig                     | 12                     |
| `M`    | Monat                                  | 12                     |
| `DD`   | Tag des Monats, zweistellig            | 08                     |
| `D`    | Tag des Monats                         | 8                      |
| `dddd` | Wochentag                              | Dienstag               |
| `ddd`  | Wochentag, kurz                        | Di                     |
| `HH`   | Stunde, 24-Stunden-Format, zweistellig | 14                     |
| `H`    | Stunde, 24-Stunden-Format              | 14                     |
| `hh`   | Stunde, 12-Stunden-Format, zweistellig | 02                     |
| `h`    | Stunde, 12-Stunden-Format              | 2                      |
| `mm`   | Minute, zweistellig                    | 05                     |
| `m`    | Minute                                 | 5                      |
| `ss`   | Sekunde, zweistellig                   | 07                     |
| `s`    | Sekunde                                | 7                      |
| `A`    | AM oder PM                             | PM                     |
| `a`    | am oder pm                             | pm                     |
| `[…]`  | der Text darin, unverändert            | `[Woche]` ergibt Woche |

Monats- und Wochentagsnamen folgen der Sprache der App, Deutsch oder Englisch.
Jedes andere Zeichen bleibt, wie es ist.

In einer Tagesnotiz aus Journal zählen Datumsangaben ab dem Tag der Notiz zur
aktuellen Uhrzeit, sodass `{{date+1d}}` in der Notiz für Montag Dienstag
ergibt.

## Filter

Ein Filter nach `|` verändert den Text, etwa `{{title|slug}}`. Mit weiteren `|`
hängst du mehrere hintereinander.

| Filter       | Bewirkt                                                        | `Café-Notizen` ergibt |
| ------------ | -------------------------------------------------------------- | --------------------- |
| `upper`      | Großbuchstaben                                                 | `CAFé-NOTIZEN`        |
| `lower`      | Kleinbuchstaben                                                | `café-notizen`        |
| `capitalize` | großer Anfangsbuchstabe                                        | `Café-Notizen`        |
| `trim`       | entfernt Leerzeichen am Anfang und Ende                        | `Café-Notizen`        |
| `slug`       | Kleinbuchstaben und Ziffern, mit `-` verbunden, für Dateinamen | `caf-notizen`         |

`upper`, `lower`, `capitalize` und `slug` kennen nur die Buchstaben A bis Z.
Umlaute und andere Buchstaben mit Akzent bleiben daher, wie sie sind, oder
fallen bei `slug` weg.
