# Vorlagen

Dieses Beispiel-Plugin baut das Menü **Neu aus Vorlage** des Kern-Plugins
Templates in TypeScript nach. Es lässt sich neben Templates installieren, ohne
es zu ersetzen, mit eigenen Einstellungen und einem eigenen Eintrag
**Neu aus Vorlage**. Sind beide Plugins an, sehen die zwei Einträge gleich aus.

Eine Vorlage ist eine deiner eigenen Notizen. Legst du daraus eine Notiz an,
übernimmt sie Titel, Inhalt und Art der Vorlage, und Platzhalter wie `{{date}}`
werden ausgefüllt (siehe **Platzhalter**).

## Vorlagen wählen

Lege unter
**Einstellungen → Plugins → Templates (TypeScript example) → Vorlagenquellen**
eines oder beides fest:

- **Vorlagenordner**: Jede Notiz in diesem Ordner, in beliebiger Tiefe, ist
  eine Vorlage.
- **Vorlagen-Tag**: Jede Notiz mit diesem Tag ist eine Vorlage.

Legst du den Ordner in den Papierkorb, setzt sich die Einstellung selbst
zurück, und Wiederherstellen setzt sie nicht wieder. Ist der Ordner eine Zeit
lang nicht erreichbar, etwa in einer verlorenen Freigabe, bleibt die
Einstellung und zeigt **Ordner nicht verfügbar**. Das Tag bleibt gewählt, auch solange keine Notiz es
trägt.

Eine Vorlage kann jede Art von Notiz sein, etwa eine Markdown-Notiz, ein
Kanban-Board oder ein Typst-Dokument. Die neue Notiz ist von derselben Art.

## Eine Notiz aus einer Vorlage machen

**Neu aus Vorlage** im Menü **Weitere Aktionen** über dem Dateibaum listet
deine Vorlagen, sobald der Ordner oder das Tag eine Notiz enthält. Klicke mit
der rechten Maustaste auf einen Ordner und wähle es dort, um die Notiz in
diesem Ordner anzulegen. Die neue Notiz öffnet sich immer.

Die Vorlagen dieses Beispiels erscheinen nicht in der Befehlspalette oder im
Erstellen-Menü auf dem Handy, und seine Einstellung
**Neue Vorlagennotizen öffnen** wirkt nicht.

Die App füllt Platzhalter über das Kern-Plugin Templates aus. Lass es deshalb
aktiviert, sonst schlägt das Anlegen fehl.

Die neue Notiz erhält die Tags der Vorlage, ohne das Vorlagen-Tag des
Kern-Plugins Templates. Verwenden beide Plugins nicht dasselbe Tag, bleibt das
**Vorlagen-Tag** dieses Beispiels an der neuen Notiz und macht sie ebenfalls
zur Vorlage.

## Entfernen

Deaktiviere dieses Plugin, um seinen Eintrag **Neu aus Vorlage** zu entfernen.
