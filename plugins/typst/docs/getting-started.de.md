# Typst

Dieses Plugin bringt Typst-Dokumente mit: Notizen in
[Typst](https://typst.app)-Auszeichnung mit einer Vorschau der gesetzten Seiten
neben dem Quelltext. Auf dem Desktop brauchen die Vorschau und die meisten
Exporte Typst-Programme auf deinem Computer; siehe **Voraussetzungen**.

Das Plugin ist standardmäßig aus, und du schaltest es einmal pro Tresor ein:
Schalte unter **Einstellungen → Plugins** für das Plugin
**In diesem Tresor aktivieren** ein.

## Ein Typst-Dokument erstellen

Wähle **Typst-Dokument** im Menü **Weitere Aktionen** über dem Dateibaum, oder
klicke mit der rechten Maustaste auf einen Ordner und wähle es dort. Auf dem
Handy steht es im Erstellen-Menü. In der Befehlspalette gibt es außerdem
**Neue Notiz aus Typst-Dokument**.

Ein neues Dokument beginnt mit einer Überschrift und einer Textzeile, die du
ersetzen kannst.

Um von deinem eigenen Layout auszugehen, lege ein Typst-Dokument in den
**Vorlagenordner** des Plugins Templates oder gib ihm dessen **Vorlagen-Tag**.
Notizen daraus sind ebenfalls Typst-Dokumente, mit ausgefüllten Platzhaltern
wie `{{title}}` und `{{date}}`.

## Ansichten

Wechsle die Ansicht mit der Ansichts-Schaltfläche im Editor:

- **Live-Vorschau** zeigt nur das gesetzte Dokument.
- **Quelltext** zeigt nur den Typst-Quelltext.
- **Geteilt** zeigt beides nebeneinander. In einem schmalen Fenster steht die
  Vorschau unter dem Quelltext.

Unter **Einstellungen → Plugins → Typst → Editor**:

- **Standardansicht** legt fest, in welcher Ansicht ein Dokument öffnet.
  Standard ist **Geteilt**, und die Einstellung gilt nur auf diesem Gerät.
- **Teilweises Rendern**, standardmäßig an, zeichnet nur die sichtbaren Seiten,
  damit lange Dokumente flüssig scrollen. Es wirkt nur mit `tinymist` und
  greift beim nächsten Öffnen einer Vorschau.

Meldet der Editor, dass `typst` nicht gefunden wurde, installiere es und drücke
**Erneut prüfen**.

## Werkzeugleiste

Die Werkzeugleiste des Editors schreibt Typst-Syntax:

- **Fett** umschließt die Auswahl mit `*…*`.
- **Kursiv** umschließt sie mit `_…_`.
- **Text → Überschrift 1** fügt `= ` ein.
- **Liste → Aufzählung** fügt `- ` ein.
- **Erweitert → Mathematik** umschließt die Auswahl mit `$ … $`.

## Exportieren

Klicke mit der rechten Maustaste auf das Dokument im Dateibaum und wähle
**Exportieren**:

- **PDF** speichert das gesetzte Dokument.
- **PNG-Seiten** und **SVG-Seiten** speichern ein Bild pro Seite, bei mehreren
  Seiten in einer ZIP-Datei. Dokumente mit mehr als 1000 Seiten lassen sich
  nicht als Bilder exportieren.
- **Typst-Quelltext** speichert die `.typ`-Datei. Das geht auch ohne `typst`.
