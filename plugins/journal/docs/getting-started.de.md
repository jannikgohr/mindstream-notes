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

Ein Klick auf einen Tag oder auf **Heute** öffnet die Tagesnotiz dieses Tages.
Gibt es sie noch nicht, wird sie angelegt. **Heutige Notiz öffnen** tut dasselbe
aus der Befehlspalette und lässt sich auf ein Tastenkürzel legen.

## Einstellungen

- **Ordner für Tagesnotizen**: Hier werden neue Tagesnotizen angelegt. Ohne
  Ordner landen sie in der obersten Ebene des Tresors.
- **Pfadformat**: Wie eine neue Tagesnotiz heißt, etwa `YYYY-MM-DD` oder
  `dddd, D MMMM YYYY`. Jeder `/` beginnt einen Ordner im Ordner für
  Tagesnotizen: `YYYY/MM-MMM/YYYY-MM-DD` legt `2026/12-Dez/2026-12-08` an und
  erstellt die Ordner, die dafür fehlen. Einen Schrägstrich im Namen schreibst
  du als `[/]`. Ändert sich das Format, bleiben vorhandene Tagesnotizen, wo sie
  sind.
- **Vorlage**: Eine Notiz, die in jede neue Tagesnotiz kopiert wird. Ihre
  Platzhalter füllt das Vorlagen-Plugin, und Datumsplatzhalter wie `{{date}}`
  verwenden den Tag der Tagesnotiz. Die Tagesnotiz erhält die Tags der Vorlage,
  außer dem Vorlagen-Tag des Vorlagen-Plugins.

## Entfernen

Deaktiviere dieses Plugin, um Journal aus der Seitenleiste zu entfernen. Deine
Tagesnotizen bleiben erhalten.
