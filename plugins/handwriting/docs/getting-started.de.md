# Handschrifterkennung

Dieses Plugin liest die Handschrift in deinen handschriftlichen Notizen und
speichert sie mit der Notiz, damit die Suche die Notiz über das Geschriebene
findet. Deine Striche ändert es nicht.

Es sendet jede Seite als Bild ihrer Striche an ein Bildmodell auf einem Server
deiner Wahl. Jeder Server, der die OpenAI-API für Chat Completions spricht,
funktioniert: ein lokaler wie Ollama, LM Studio oder llama.cpp oder ein
gehosteter.

## Einrichten

Das Plugin ist standardmäßig aus, und du schaltest es einmal pro Tresor ein.

1. Schalte unter **Einstellungen → Plugins** für das Plugin
   **In diesem Tresor aktivieren** ein.
2. Trage unter
   **Einstellungen → Plugins → Handwriting recognition (OpenAI-compatible)**
   im Bereich **Modellserver** die **Server-URL** ein. Das ist die Adresse vor
   `/chat/completions`, etwa `http://localhost:11434/v1` für Ollama.
3. Trage ein **Modell** ein, das Bilder liest, etwa `qwen2.5vl`.
4. Trage einen **API-Schlüssel** ein, falls der Server einen braucht.

Das Plugin liest dann jede Seite ohne aktuellen Text in all deinen
handschriftlichen Notizen. Danach liest es eine Seite 5 Sekunden, nachdem du
aufgehört hast, darauf zu schreiben, und nur, wenn sich ihre Striche geändert
haben.

Im Browser muss der Server den Ursprung der App erlauben (CORS), und eine über
HTTPS ausgelieferte App erreicht nur HTTPS-Server oder einen auf demselben
Computer.

## Was dein Gerät verlässt

Das Bild jeder geänderten Seite geht an die Server-URL und nirgendwohin sonst.
Der erkannte Text wird in der Notiz gespeichert und mit ihr synchronisiert.

Der API-Schlüssel bleibt auf diesem Gerät. Die Desktop- und die Android-App
verschlüsseln ihn mit einem Schlüssel aus dem Schlüsselspeicher des Systems,
unter Linux braucht das Speichern daher einen Secret-Service-Anbieter wie GNOME
Keyring oder KeePassXC. Backups lassen den Schlüssel weg, trage ihn nach dem
Wiederherstellen also erneut ein.

## Ein Gerät genügt

Trage den Server auf nur einem Gerät ein, oder stelle auf den anderen
**Erkennung auf diesem Gerät** auf **Keine**. Zwei Geräte, die beide erkennen,
können dieselbe Seite lesen, bevor das erste Ergebnis synchronisiert ist, und
senden sie dann zweimal an den Server.

## Text ansehen und entfernen

- **Ink-Einstellungen → Erkannter Text** in der Werkzeugleiste einer
  handschriftlichen Notiz zeigt den Text jeder Seite und ob er aktuell,
  veraltet oder noch nicht gelesen ist.
- **Hintergrundarbeit** in den Einstellungen dieses Plugins zeigt wartende und
  fehlgeschlagene Seiten, mit der Fehlermeldung des Servers und einer
  Schaltfläche **Erneut versuchen**.
- **Erkannten Text entfernen** unter **Einstellungen → Daten & Backup → Suche**
  löscht den Text aus allen handschriftlichen Notizen, die du bearbeiten
  darfst, auf allen Geräten, mit denen die Notizen synchronisieren. Ein Gerät,
  auf dem die Erkennung noch an ist, liest die Seiten erneut. Außerdem liest
  dieses Gerät keine Seiten mehr, bis du dieses Plugin an derselben Stelle unter
  **Erkennung auf diesem Gerät** wieder wählst.

## Ausschalten

Deaktivierst du das Plugin, enden seine Anfragen sofort und wartende Seiten
werden verworfen. Bereits gespeicherter Text bleibt in deinen Notizen;
entferne ihn mit **Erkannten Text entfernen**.
