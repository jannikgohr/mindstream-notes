# Voraussetzungen

Auf dem Desktop führt das Plugin Typst-Programme aus, die auf deinem Computer
installiert sind. Die App bringt sie nicht mit.

## `typst` installieren

Installiere das Kommandozeilenprogramm
[`typst`](https://github.com/typst/typst), zum Beispiel:

- macOS: `brew install typst`
- Windows: `winget install --id Typst.Typst`
- Jedes System mit Rust: `cargo install --locked typst-cli`

Das Plugin kompiliert deinen Quelltext damit, zeigt das Ergebnis als Vorschau
und nutzt es für die Exporte **PDF**, **PNG-Seiten** und **SVG-Seiten**.

Fehlt `typst`, bleiben diese drei Exporte im Menü **Exportieren**, schlagen
aber mit einem Fehler fehl, und **Typst-Quelltext** funktioniert weiter. Fehlen
`typst` und `tinymist`, öffnen sich Typst-Dokumente nur als Quelltext, ohne
Vorschau.

## `tinymist` für eine schnellere Vorschau ergänzen

Ist [`tinymist`](https://github.com/Myriad-Dreamin/tinymist) installiert,
aktualisiert sich die Vorschau beim Tippen, und ein Klick in die Vorschau setzt
den Cursor an die passende Stelle im Quelltext. Die Vorschau erscheint dann
auch ohne `typst`. Fehlt `tinymist`, kompiliert das Plugin das ganze Dokument
mit `typst` neu, kurz nachdem du aufgehört hast zu tippen.

## Prüfen, ob die App sie findet

**Native Werkzeuge** in den Einstellungen dieses Plugins listet beide
Programme. **Prüfen** zeigt **Im PATH gefunden** mit der gefundenen Datei oder
**Nicht im PATH gefunden**.

Die App sucht in den Ordnern des `PATH`, mit dem sie gestartet wurde, und der
kann sich von dem deines Terminals unterscheiden. Findet **Prüfen** ein
Programm nicht, das dein Terminal findet, starte die App aus diesem Terminal.

## Andere Plattformen

- Android: Typst-Dokumente öffnen sich nur als Quelltext, ohne Vorschau.
  **PDF**, **PNG-Seiten** und **SVG-Seiten** schlagen mit einem Fehler fehl.
- Web-App: Ein Typst-Compiler ist eingebaut, du installierst also nichts. Er
  wird beim ersten Anzeigen einer Vorschau heruntergeladen und übernimmt die
  Vorschau und alle Exporte. Er hat nur die Schriften, die Typst mitbringt,
  Dokumente können keine Pakete oder anderen Dateien nutzen, und eine
  `tinymist`-Vorschau gibt es nicht.
