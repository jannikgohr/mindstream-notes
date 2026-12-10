# LanguageTool

Dieses Plugin sendet deinen Notiztext an einen LanguageTool-Server und markiert,
was das Wörterbuch der App nicht beurteilen kann: Kongruenz, Zeichensetzung,
Wortstellung und Stil. Standardmäßig übernimmt es auch die Rechtschreibung.
LanguageTool bewertet den ganzen Satz, seine Vorschläge sind deshalb meist
besser als die des Wörterbuchs.

Es funktioniert in der Desktop- und der Android-App. In der Web-App prüft dein
Browser die Rechtschreibung, dort funktioniert stattdessen die
LanguageTool-Browsererweiterung.

Es prüft nichts, solange unter **Einstellungen → Sprache → Rechtschreibung**
nicht **Rechtschreibung prüfen** an und dort unter **Sprachen** mindestens eine
Sprache gewählt ist. Schaltest du **Rechtschreibung prüfen** aus, enden auch
die Grammatik- und Stilmarkierungen.

## Bevor du es einschaltest

**Bei jeder Prüfung geht dein Notiztext an den eingestellten Server.** Solange
keine **Server-URL** eingetragen ist, wird nichts gesendet. Wenn kein
Drittanbieter deine Notizen lesen soll, betreibe einen eigenen Server.

## Einen eigenen Server betreiben

Das Docker-Image `erikvl87/languagetool` läuft ohne weitere Konfiguration:

```bash
docker run -d --rm -p 8081:8010 erikvl87/languagetool
```

Schalte das Plugin ein, trage dann unter
**Einstellungen → Plugins → LanguageTool → Server** `http://localhost:8081` als
**Server-URL** ein und lass **Konto-E-Mail** und **API-Schlüssel** leer.

Dem Image fehlen die N-Gramm-Daten, mit denen LanguageTool Verwechslungen
echter Wörter wie `das` und `dass` findet. Mit ihnen werden die Ergebnisse
deutlich besser, sie belegen aber mehrere Gigabyte. Wie du sie hinzufügst,
steht in der Dokumentation des Images.

**Prüfen** unter **Textprüfer** bestätigt, dass der Server antwortet, dass es
LanguageTool ist und dass Konto-E-Mail und API-Schlüssel funktionieren, falls
du sie eingetragen hast. Gewählte Sprachen, die der Server nicht hat, stehen
hinter **Von diesem Server nicht angeboten:**. Wie gründlich der Server prüft,
testet es nicht, ein Server ohne N-Gramme besteht also.

## Die gehostete API nutzen

Trage `https://api.languagetoolplus.com` als **Server-URL** ein und gib
**Konto-E-Mail** und **API-Schlüssel** deines LanguageTool-Kontos ein. Die API
braucht beides.

Deinen Notiztext verarbeitet dann LanguageTool nach seiner eigenen
Datenschutzerklärung. Die kostenlose Stufe ist begrenzt. Stößt eine Prüfung an
die Grenze, verwirft die App deren Ergebnisse, und das Wörterbuch übernimmt die
Rechtschreibung, bis die nächste Prüfung gelingt.

## Einstellungen

Diese findest du unter **Einstellungen → Plugins → LanguageTool → Server**.

| Einstellung                     | Was sie bewirkt                                                                                 |
| ------------------------------- | ----------------------------------------------------------------------------------------------- |
| **Auch Rechtschreibung prüfen** | Standardmäßig an. Schalte es aus, damit das Wörterbuch der App die Rechtschreibung prüft.       |
| **Server-URL**                  | Die Adresse des Servers. Leer bedeutet, dass nichts geprüft wird. `/v2` am Ende ist in Ordnung. |
| **Konto-E-Mail**                | Nur für die gehostete API.                                                                      |
| **API-Schlüssel**               | Nur für die gehostete API.                                                                      |

Alle vier gelten nur auf diesem Gerät und werden nicht synchronisiert. Die
Desktop- und die Android-App verschlüsseln den API-Schlüssel mit einem
Schlüssel aus dem Schlüsselspeicher des Systems, unter Linux braucht das
Speichern daher einen Secret-Service-Anbieter wie GNOME Keyring oder KeePassXC.
Backups lassen den Schlüssel weg, trage ihn nach dem Wiederherstellen also
erneut ein.

## Was du siehst

Rote Wellenlinien markieren Rechtschreibung, gelbe Wellenlinien Grammatik und
blaue gepunktete Linien Stil. Ein Rechtsklick auf ein markiertes Wort, auf dem
Handy langes Drücken, zeigt die Vorschläge von LanguageTool in seiner eigenen
Reihenfolge.

Wörter unter **Persönliches Wörterbuch** werden nie als falsch geschrieben
markiert.

Ist unter **Sprachen** nur eine Sprache gewählt, nennt die App dem Server diese
Sprache. Sind es mehrere, erkennt der Server die Sprache für jeden Teil der
Notiz und wählt dabei unter den gewählten.

## Wenn der Server langsam oder nicht erreichbar ist

Rechtschreibfehler markiert immer nur ein Prüfer. Prüft LanguageTool die
Rechtschreibung, wartet das Wörterbuch der App einige Sekunden auf seine
Antwort und markiert die Rechtschreibung dann selbst, bis LanguageTool
antwortet.

Ist der Server nicht erreichbar oder schlägt ein Teil einer langen Notiz fehl,
verwirft die App die Ergebnisse dieser Prüfung. Das Wörterbuch prüft weiter die
Rechtschreibung, Grammatik- und Stilmarkierungen fehlen, bis der Server wieder
erreichbar ist, und **Textprüfer** zeigt **Fehlerhaft** mit dem Fehler.
