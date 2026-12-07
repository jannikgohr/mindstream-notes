# Callouts

Callouts sind Zitate, deren erste Zeile mit einem Typ in eckigen Klammern
beginnt. Obsidian und GitHub schreiben sie gleich:

```markdown
> [!note] Ein optionaler Titel
> Der Inhalt des Callouts.
```

Mit diesem Plugin zeigt der Markdown-Editor sie als farbige Boxen. Die Notiz
enthält weiterhin ein gewöhnliches Zitat. Schaltest du das Plugin aus, ändert
sich an der Datei nichts: Callouts erscheinen wieder als einfache Zitate.

## Typen

Der Typ bestimmt die Farbe. Ohne Titel wird der Typ angezeigt.

Bekannte Typen bekommen außerdem ein Symbol. Solange der Cursor nicht in der
ersten Zeile des Callouts steht, ersetzt das Symbol `[!typ]`. Setzt du den
Cursor oder eine Auswahl in diese Zeile oder klickst du auf das Symbol,
erscheint die Markierung wieder und lässt sich bearbeiten. Unbekannte Typen
behalten ihre Markierung und bekommen kein Symbol.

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

- Ein `+` oder `-` nach dem Typ (`[!tip]-`) bleibt in der Notiz erhalten, aber
  Callouts lassen sich nicht einklappen.
- Callouts erscheinen im Markdown-Editor. Quelltextansicht, Versionsverlauf und
  Exporte zeigen das Zitat so, wie es geschrieben ist.
