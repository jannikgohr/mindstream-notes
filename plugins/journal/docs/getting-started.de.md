# Journal

**Journal** in der Seitenleiste zeigt einen Monatskalender. Auf dem Handy
öffnet ihn die Kalender-Schaltfläche über deinen Notizen.

- Ein Punkt markiert einen Tag mit Tagesnotiz. Graue Punkte, bis zu drei,
  zählen die anderen Notizen, die an dem Tag erstellt oder zuletzt bearbeitet
  wurden.
- Klicke auf einen Tag, um seine Notizen unter dem Kalender aufzulisten: zuerst
  seine Tagesnotiz, dann bis zu 100 weitere, die zuletzt bearbeiteten zuerst.
  Eine Notiz, die an dem Tag bearbeitet, aber an einem anderen erstellt wurde,
  ist als **Bearbeitet** markiert.
- Ein Doppelklick auf einen Tag oder **Tagesnotiz erstellen** oben oder unter
  dem Kalender öffnet die Tagesnotiz des gewählten Tages. Gibt es sie noch
  nicht, legt Journal sie an.
- **Zu heute springen** führt zurück zu heute.
- **Heutige Notiz öffnen** in der Befehlspalette öffnet die heutige Tagesnotiz
  oder legt sie an. Ein Tastenkürzel dafür vergibst du unter
  **Einstellungen → Tastenkürzel**.

Bekannt ist nur die letzte Bearbeitung einer Notiz, daher verschwindet eine
bearbeitete Notiz vom Tag ihrer früheren Bearbeitung.

## Welche Notiz die Tagesnotiz ist

Journal markiert jede Tagesnotiz, die es anlegt, mit ihrem Tag. Die Notiz
bleibt die Tagesnotiz dieses Tages, wenn du sie umbenennst, verschiebst oder
die Einstellungen änderst, und sie erscheint nur an ihrem eigenen Tag. Eine
Notiz, die du selbst angelegt hast, ist eine gewöhnliche Notiz, auch wenn ihr
Name ein Datum ist, und ebenso eine Tagesnotiz aus Mindstream 0.4 oder älter.

Haben zwei Notizen denselben Tag, weil zwei Geräte offline je eine angelegt
haben, ist die zuerst angelegte die Tagesnotiz. Eine Tagesnotiz im Papierkorb
zählt nicht, beim Öffnen ihres Tages entsteht also eine neue. Notizen in einem
Ordner, den jemand mit dir teilt, sind nie Tagesnotizen.

## Einstellungen

Diese findest du unter **Einstellungen → Plugins → Journal** im Bereich
**Tagesnotizen**.

- **Ordner für Tagesnotizen**: wo neue Tagesnotizen landen. Ohne Ordner landen
  sie in der obersten Ebene des Tresors. Wählst du einen Ordner, den jemand mit
  dir teilt, schlägt das Anlegen einer Tagesnotiz fehl.
- **Pfadformat**: wie eine neue Tagesnotiz heißt und in welchen Ordnern sie
  landet. Standard ist `YYYY-MM-DD`. Siehe **Pfadformat** unten.
- **Vorlage**: eine Notiz, die in jede neue Tagesnotiz kopiert wird. Das Plugin
  Templates füllt ihre Platzhalter, und Datumsplatzhalter wie `{{date}}`
  verwenden den Tag der Tagesnotiz. Die Tagesnotiz erhält außerdem die Tags der
  Vorlage, außer dem **Vorlagen-Tag** des Plugins Templates. Ist das Plugin
  Templates deaktiviert, liegt die Vorlage im Papierkorb oder ist das Plugin für
  die Notizart der Vorlage deaktiviert, beginnt eine neue Tagesnotiz leer.

## Pfadformat

Das Pfadformat schreibst du mit den Kürzeln unten. Für die Tagesnotiz vom
Dienstag, 8. Dezember 2026, ergibt `YYYY-MM-DD` den Namen `2026-12-08` und
`dddd, D. MMMM YYYY` den Namen `Dienstag, 8. Dezember 2026`.

| Kürzel | Ergibt                      | Beispiel               |
| ------ | --------------------------- | ---------------------- |
| `YYYY` | Jahr                        | 2026                   |
| `YY`   | Jahr, zweistellig           | 26                     |
| `MMMM` | Monatsname                  | Dezember               |
| `MMM`  | Monatsname, kurz            | Dez                    |
| `MM`   | Monat, zweistellig          | 12                     |
| `M`    | Monat                       | 12                     |
| `DD`   | Tag des Monats, zweistellig | 08                     |
| `D`    | Tag des Monats              | 8                      |
| `dddd` | Wochentag                   | Dienstag               |
| `ddd`  | Wochentag, kurz             | Di                     |
| `[…]`  | der Text darin, unverändert | `[Woche]` ergibt Woche |

Kürzel-Buchstaben werden überall im Format zu Datum oder Uhrzeit, auch mitten
in einem Wort: Aus `Tagesnotiz` wird `Tpmge0notiz`. Setze Wörter in eckige
Klammern, etwa `[Tagesnotiz] YYYY-MM-DD`. Andere Zeichen bleiben, wie sie sind.
Monats- und Wochentagsnamen folgen der Sprache der App, Deutsch oder Englisch.

Die Uhrzeit-Kürzel von der Seite **Platzhalter** des Plugins Templates
funktionieren auch, aber eine Tagesnotiz wird um 12:00 Uhr ihres Tages
benannt, sie ergeben also immer Mittag.

Jeder `/` beginnt einen Ordner im Ordner für Tagesnotizen, und der letzte Teil
benennt die Notiz. `YYYY/MM-MMM/YYYY-MM-DD` legt die Notiz für den 8. Dezember
2026 als `2026` › `12-Dez` › `2026-12-08` ab. Fehlende Ordner legt Journal an,
gleichnamige vorhandene verwendet es. Einen Schrägstrich im Namen schreibst du
in eckigen Klammern: `[/]`.

Änderst du das Format, bleiben vorhandene Tagesnotizen, wo sie sind.

## Entfernen

Deaktiviere dieses Plugin, um Journal aus der Seitenleiste zu entfernen. Deine
Tagesnotizen bleiben erhalten.
