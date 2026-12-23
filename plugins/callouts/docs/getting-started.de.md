# Callouts

Ein Callout ist ein Zitat, dessen erste Zeile mit einem Typ in eckigen
Klammern beginnt, so wie in Obsidian und GitHub:

```markdown
> [!note] Ein optionaler Titel
> Der Inhalt des Callouts.
```

Um eines zu schreiben, beginne ein Zitat mit `>` und einem Leerzeichen und
tippe dann die Markierung, ein Leerzeichen und, wenn du willst, einen Titel.
Der Markdown-Editor zeigt es als farbige Box.

Die Notiz enthält weiterhin ein gewöhnliches Zitat. Schaltest du das Plugin
aus, erscheinen Callouts wieder als einfache Zitate, und an der Notiz ändert
sich nichts.

## Typen

Der Typ bestimmt die Farbe. Ohne Titel zeigt die Box den Typ als Titel, aus
`[!my-type]` wird also "My type".

Bekannte Typen bekommen außerdem ein Symbol, das `[!typ]` ersetzt, solange der
Cursor nicht in dieser Zeile steht. Setze den Cursor in die Zeile oder klicke
auf das Symbol, um die Markierung zu bearbeiten. Unbekannte Typen behalten ihre
sichtbare Markierung und bekommen kein Symbol.

| Farbe  | Typen                                                                      |
| ------ | -------------------------------------------------------------------------- |
| Blau   | `note`, `info`, `todo`, `abstract`, `summary`, `tldr` und unbekannte Typen |
| Akzent | `tip`, `hint`, `important`, `example`                                      |
| Grün   | `success`, `check`, `done`                                                 |
| Gelb   | `warning`, `caution`, `attention`, `question`, `help`, `faq`               |
| Rot    | `danger`, `error`, `failure`, `fail`, `missing`, `bug`                     |
| Grau   | `quote`, `cite`                                                            |

Groß- und Kleinschreibung spielt keine Rolle, GitHubs `[!WARNING]` funktioniert
also auch.

## Grenzen

- Callouts lassen sich nicht einklappen. Ein `+` oder `-` nach dem Typ
  (`[!tip]-`) bleibt für andere Apps in der Notiz erhalten.
- Nur der Markdown-Editor zeigt Callouts. Versionsverlauf und Exporte zeigen
  das Zitat so, wie es geschrieben ist.
- Ein Backslash verhindert keinen Callout: `> \[!note]` wird zu einem, und das
  nächste Speichern entfernt den Backslash. Schreibe die Markierung stattdessen
  als Inline-Code.
