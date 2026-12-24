# Vorlagen

Eine Vorlage ist eine deiner eigenen Notizen. Legst du daraus eine Notiz an,
übernimmt sie Titel, Inhalt und Art der Vorlage, und Platzhalter wie `{{date}}`
werden ausgefüllt (siehe **Platzhalter**). Eingebaute Vorlagen gibt es nicht.

## Vorlagen wählen

Lege unter **Einstellungen → Plugins → Templates → Vorlagenquellen** eines
oder beides fest:

- **Vorlagenordner**: Jede Notiz in diesem Ordner, in beliebiger Tiefe, ist
  eine Vorlage.
- **Vorlagen-Tag**: Jede Notiz mit diesem Tag ist eine Vorlage.

Legst du den Ordner in den Papierkorb, setzt sich die Einstellung selbst
zurück, und Wiederherstellen setzt sie nicht wieder. Ist der Ordner eine Zeit
lang nicht erreichbar, etwa in einer verlorenen Freigabe, bleibt die
Einstellung und zeigt **Ordner nicht verfügbar**. Das Tag bleibt gewählt, auch
solange keine Notiz es trägt.

Eine Vorlage kann jede Art von Notiz sein, etwa eine Markdown-Notiz, ein
Typst-Dokument oder ein Kanban-Board mit seinen Karten. Die neue Notiz ist von
derselben Art.
Solange das Plugin einer Art deaktiviert ist, werden ihre Notizen nicht als
Vorlagen angeboten.

Ein Kanban-Board, eine Zeichnung, eine handschriftliche Notiz oder ein PDF wird
unverändert kopiert, Platzhalter auf den Karten oder Seiten bleiben also stehen.
Im Titel werden sie ausgefüllt.

## Eine Notiz aus einer Vorlage machen

- **Neu aus Vorlage** im Menü **Weitere Aktionen** über dem Dateibaum listet
  deine Vorlagen. Es erscheint, sobald der Ordner oder das Tag eine Notiz
  enthält. Mit **Aktionen neu anordnen** im selben Menü holst du es in die
  Werkzeugleiste.
- Klicke mit der rechten Maustaste auf einen Ordner und wähle
  **Neu aus Vorlage**, um die Notiz in diesem Ordner anzulegen.
- Die Befehlspalette bietet für jede Vorlage **Neue Notiz aus …** und
  **… in Notiz einfügen**. Letzteres fügt den Text der Vorlage am Cursor der
  geöffneten Markdown-Notiz ein. Zeichnungen, handschriftliche Notizen und PDFs
  haben keinen Text zum Einfügen.
- Auf dem Handy listet das Erstellen-Menü jede Vorlage mit Namen.

Die neue Notiz erhält die Tags der Vorlage, außer dem Vorlagen-Tag, damit sie
nicht selbst zur Vorlage wird.

**Neue Vorlagennotizen öffnen**, standardmäßig an und nur für dieses Gerät,
legt fest, ob sich eine aus einer Vorlage erstellte Notiz im Editor öffnet.

## Entfernen

Deaktivierst du dieses Plugin, verschwinden **Neu aus Vorlage** und die
Vorlagen in der Befehlspalette und den Erstellen-Menüs. Deine Vorlagennotizen
bleiben, wie sie sind, und die Einstellung **Vorlage** von Journal füllt keine
Tagesnotizen mehr.
