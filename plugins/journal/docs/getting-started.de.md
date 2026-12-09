# Journal

**Journal** in der Seitenleiste zeigt einen Monatskalender. Ein Punkt markiert
einen Tag mit Tagesnotiz; graue Punkte zählen die anderen Notizen, die an dem
Tag erstellt oder zuletzt bearbeitet wurden. Für den gewählten Tag stehen sie
unter dem Kalender: bis zu 100, die zuletzt bearbeiteten zuerst. Eine Notiz, die an
einem Tag bearbeitet, aber nicht erstellt wurde, ist als **Bearbeitet**
markiert. Bekannt ist nur die letzte Bearbeitung, daher verschwindet eine Notiz
vom Tag einer früheren Bearbeitung.

Eine Tagesnotiz erscheint nur an ihrem eigenen Tag, auch wenn sie an einem
anderen geschrieben wurde. Journal markiert jede Tagesnotiz, die es anlegt, mit
ihrem Tag. Sie bleibt daher eine Tagesnotiz, wenn du sie umbenennst,
verschiebst oder die Einstellungen änderst. Eine Notiz, die du selbst angelegt
hast, oder eine aus der Zeit, bevor Journal sie markiert hat, ist eine
gewöhnliche Notiz. Sind zwei Notizen mit demselben Tag markiert (zwei Geräte
haben offline je eine angelegt), ist die zuerst angelegte die Tagesnotiz.
Tagesnotizen in einem Ordner, den jemand anderes mit dir teilt, zählen nicht.
Der Kalender erkennt Tagesnotizen für die Tage, die er zeigt; eine für einen
weiter entfernten Tag erscheint als gewöhnliche Notiz am Tag, an dem sie
geschrieben wurde.

Ein Klick auf einen Tag zeigt seine Notizen, **Zu heute springen** führt zurück
zu heute. Ein Doppelklick auf einen Tag oder **Tagesnotiz erstellen** oben oder
unter dem Kalender öffnet die Tagesnotiz des gewählten Tages; gibt es sie noch
nicht, wird sie angelegt. **Heutige Notiz öffnen** tut dasselbe für heute aus
der Befehlspalette und lässt sich auf ein Tastenkürzel legen.

## Einstellungen

- **Ordner für Tagesnotizen**: Hier werden neue Tagesnotizen angelegt. Ohne
  Ordner landen sie in der obersten Ebene des Tresors.
- **Pfadformat**: Wie eine neue Tagesnotiz heißt und wo sie landet. Siehe
  **Pfadformat** unten.
- **Vorlage**: Eine Notiz, die in jede neue Tagesnotiz kopiert wird. Ihre
  Platzhalter füllt das Vorlagen-Plugin, und Datumsplatzhalter wie `{{date}}`
  verwenden den Tag der Tagesnotiz. Die Tagesnotiz erhält die Tags der Vorlage,
  außer dem Vorlagen-Tag des Vorlagen-Plugins. Das Vorlagen-Plugin muss
  aktiviert sein; ohne es beginnt eine neue Tagesnotiz leer.

## Pfadformat

Das Pfadformat schreibst du mit den Platzhaltern unten. `YYYY-MM-DD` nennt die
Tagesnotiz für den 8. Dezember 2026 `2026-12-08`, und `dddd, D. MMMM YYYY`
nennt sie `Dienstag, 8. Dezember 2026`.

| Platzhalter | Ergibt                          | Beispiel  |
| ----------- | ------------------------------- | --------- |
| `YYYY`      | Jahr                            | 2026      |
| `YY`        | Jahr, zweistellig               | 26        |
| `MMMM`      | Monatsname                      | Dezember  |
| `MMM`       | Monatsname, kurz                | Dez       |
| `MM`        | Monat, zweistellig              | 03        |
| `M`         | Monat                           | 3         |
| `DD`        | Tag des Monats, zweistellig     | 08        |
| `D`         | Tag des Monats                  | 8         |
| `dddd`      | Wochentag                       | Dienstag  |
| `ddd`       | Wochentag, kurz                 | Di        |
| `HH`        | Stunde, 24 Stunden, zweistellig | 09        |
| `H`         | Stunde, 24 Stunden              | 9         |
| `hh`        | Stunde, 12 Stunden, zweistellig | 09        |
| `h`         | Stunde, 12 Stunden              | 9         |
| `mm`        | Minute, zweistellig             | 05        |
| `m`         | Minute                          | 5         |
| `ss`        | Sekunde, zweistellig            | 07        |
| `s`         | Sekunde                         | 7         |
| `A`         | AM oder PM                      | AM        |
| `a`         | am oder pm                      | am        |
| `[…]`       | der Text darin, unverändert     | `[Woche]` |

Monats- und Wochentagsnamen folgen der Sprache der App: Deutsch oder Englisch.
Eine Tagesnotiz wird etwa zur Mittagszeit ihres Tages benannt, daher nützen die
Uhrzeit-Platzhalter hier wenig.

Jeder `/` beginnt einen Ordner im Ordner für Tagesnotizen, ohne einen solchen
in der obersten Ebene des Tresors, und der letzte Teil benennt die Notiz.
`YYYY/MM-MMM/YYYY-MM-DD` legt die Notiz für den 8. Dezember 2026 als `2026` ›
`12-Dez` › `2026-12-08` ab und erstellt die Ordner, die dafür fehlen. Ein Ordner,
der den Namen schon trägt, wird verwendet. Einen Schrägstrich im Namen schreibst
du in eckigen Klammern: `[/]`. Ändert sich das Format, bleiben vorhandene
Tagesnotizen, wo sie sind.

## Entfernen

Deaktiviere dieses Plugin, um Journal aus der Seitenleiste zu entfernen. Deine
Tagesnotizen bleiben erhalten.
