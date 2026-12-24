# Graph

**Graphansicht öffnen** zeigt deinen ganzen Tresor als Graph in einem Tab.
Notizen sind Punkte, Schlagwörter Ringe. Linien verbinden eine Notiz mit den
Notizen, auf die sie verweist, und mit ihren Schlagwörtern. Je mehr
Verknüpfungen eine Notiz hat, desto größer ihr Punkt. **Graphansicht öffnen**
findest du in der Befehlspalette. Unter **Einstellungen → Tastenkürzel** kannst
du ihr ein Tastenkürzel geben, und die Ansicht **Lokaler Graph** hat eine
Schaltfläche dafür.

**Lokaler Graph** in der Seitenleiste zeigt die geöffnete Notiz und die Notizen
und Schlagwörter in ihrer Nähe und folgt dir, wenn du die Notiz wechselst.
Solange der ganze Tresor vorne ist, bleibt er bei der Notiz, die du davor
geöffnet hattest.

- Klicke auf eine Notiz, um sie zu öffnen.
- Klicke auf ein Schlagwort, um nur die Notizen in seiner Nähe zu sehen.
  **Ganzen Tresor zeigen** im Tab oder **Zurück zur offenen Notiz** in der
  Seitenleiste kehrt zurück.
- Ziehe eine Notiz, um sie zu verschieben, und scrolle zum Zoomen. Um die
  Ansicht zu verschieben, ziehe den Hintergrund oder ziehe irgendwo mit der
  mittleren oder rechten Maustaste. Namen erscheinen beim Hineinzoomen, die
  größten Notizen zuerst.
- Zeige auf eine Notiz, um hervorzuheben, womit sie verknüpft ist.
- Der ganze Tresor wächst beim Öffnen an seinen Platz, die älteste Notiz
  zuerst, außer dein System ist auf reduzierte Bewegung eingestellt.
  **Wachstum des Graphen erneut abspielen**, die Abspiel-Schaltfläche oben
  rechts, zeigt es noch einmal, in beiden Graphen.

Auf dem Handy öffnet die Graph-Schaltfläche über deinen Notizen den ganzen
Tresor. Tippe auf eine Notiz, um hervorzuheben, womit sie verknüpft ist, und
dann auf **Öffnen**, um sie zu öffnen. Ziehe mit einem Finger, um die Ansicht
zu verschieben, und zoome mit zwei Fingern. Um eine Notiz zu verschieben, lass
den Finger einen Moment auf ihr ruhen, bevor du ziehst. Einen lokalen Graphen
gibt es auf dem Handy noch nicht.

Verknüpfungen sind Links auf andere Notizen im Text einer Markdown-Notiz, etwa
mit `[[` angelegte. Andere Notizarten tragen keine bei.

## Einstellungen

**Graph-Einstellungen**, die Regler-Schaltfläche oben rechts im Graphen,
öffnet die Einstellungen neben dem Graphen. Es sind dieselben wie unter
**Einstellungen → Plugins → Graph**, und beide Graphen teilen sie.

Filter:

- **Nur Notizen zeigen mit**: Text, der im Titel, Ordner oder in den
  Schlagwörtern einer Notiz gesucht wird. Leer zeigt alle Notizen.
- **Schlagwörter zeigen**: ob Schlagwörter gezeichnet werden, verbunden mit
  ihren Notizen.
- **Unverknüpfte Notizen zeigen**: ob Notizen ohne Verknüpfungen gezeichnet
  werden. Solange **Schlagwörter zeigen** an ist, zählt ein Schlagwort als
  Verknüpfung.
- **Verknüpfungstiefe um die offene Notiz**: wie weit der lokale Graph oder der
  Graph um ein angeklicktes Schlagwort reicht, von 1 bis 5. 1 zeigt nur, was
  direkt verknüpft ist.

Farben:

- **Notizen einfärben nach**: nach dem obersten Ordner (Standard), dem
  alphabetisch ersten Schlagwort oder gar nicht. Gibt es nur einen obersten
  Ordner, zählen stattdessen die Ordner darin.
- **Verknüpfungen nach Richtung färben**: rund um die Notiz, auf die du zeigst,
  und um die offene Notiz im lokalen Graphen bekommen Notizen, auf die sie
  verweist, Notizen, die auf sie verweisen, und Notizen, die beides tun, je
  eine eigene Farbe. Eine Legende benennt sie.

Kräfte, jeweils in Prozent des Üblichen:

- **Zug zur Mitte**: wie eng der Graph zusammengezogen wird.
- **Abstoßung**: wie stark Notizen einander wegdrücken.
- **Zug der Verknüpfungen**: wie stark eine Verknüpfung ihre beiden Notizen
  zusammenzieht.
- **Länge der Verknüpfungen**: wie lang eine Verknüpfung sein möchte.

Im Bereich **Graph-Einstellungen** halten **Voreinstellungen** einen Satz
dieser Einstellungen unter einem Namen fest. Gib einen Namen ein und drücke
**Speichern**, dann wähle die Voreinstellung aus der Liste, um ihre
Einstellungen zurückzuholen. Änderst du eine Einstellung, während eine
Voreinstellung in Gebrauch ist, markiert die Liste sie als geändert. Die
Speichern-Schaltfläche daneben schreibt die Änderung in die Voreinstellung, der
Stift benennt sie um und der Papierkorb löscht sie. **Standard** in der Liste
und **Auf Standard zurücksetzen** setzen jede Einstellung zurück.

## Entfernen

Deaktiviere dieses Plugin, um den Graphen aus der Seitenleiste zu entfernen und
seinen Tab zu schließen. Deine Notizen und ihre Verknüpfungen bleiben, wie sie
sind.
