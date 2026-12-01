# Handschrifterkennung

Dieses Plugin liest die Handschrift auf deinen Seiten und speichert sie mit
der Notiz, damit die Suche die Notiz über das Geschriebene findet. Deine
Striche ändert es nicht.

Es sendet jede Seite als Bild ihrer Striche an ein Bildmodell auf einem Server
deiner Wahl. Alles, was die OpenAI-API für Chat Completions spricht,
funktioniert: ein lokaler Server wie Ollama, LM Studio oder llama.cpp oder ein
gehosteter.

## Einrichten

1. Trage die **Server-URL** ein, etwa `http://localhost:11434/v1` für Ollama.
2. Trage ein **Modell** ein, das Bilder liest, etwa `qwen2.5vl`.
3. Trage einen **API-Schlüssel** ein, falls der Server einen braucht.

Seiten werden einige Sekunden nach dem Schreiben gelesen, bestehende Notizen
einmal nach dem Einrichten. Eine Seite wird erst wieder gelesen, wenn sich
ihre Striche ändern.

## Was dein Gerät verlässt

Das Bild jeder geänderten Seite geht an die Server-URL und nirgendwohin sonst.
Der erkannte Text wird in der Notiz gespeichert und mit ihr synchronisiert.
Der API-Schlüssel bleibt auf diesem Gerät und ist nicht Teil von Backups.

## Text ansehen und entfernen

- **Erkannter Text** im Menü einer Handschriftnotiz zeigt den Text jeder Seite
  und ob er aktuell, veraltet oder noch nicht gelesen ist.
- **Hintergrundarbeit** in den Einstellungen dieses Plugins zeigt wartende und
  fehlgeschlagene Seiten mit der Fehlermeldung des Servers.
- **Erkannten Text entfernen** unter Einstellungen → Suche löscht den Text aus
  allen Handschriftnotizen, die du bearbeiten darfst, und hält dieses Gerät
  vom Lesen ab, bis du wieder eine Erkennung wählst.

## Ein Gerät genügt

Schalte die Erkennung an einem Ort ein. Zwei Geräte, die beide erkennen,
können dieselbe Seite lesen, bevor das erste Ergebnis synchronisiert ist.

## Ausschalten

Wenn du das Plugin ausschaltest, enden alle Anfragen sofort und wartende
Seiten werden verworfen. Bereits gespeicherter Text bleibt in deinen Notizen;
entferne ihn mit **Erkannten Text entfernen**.
