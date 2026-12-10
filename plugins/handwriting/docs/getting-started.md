# Handwriting recognition

This plugin reads the handwriting in your handwritten notes and stores it with
the note, so search finds the note by what you wrote. It does not change your
strokes.

It sends each page, as an image of its strokes, to a vision model on a server
you choose. Any server that speaks the OpenAI chat completions API works: a
local one such as Ollama, LM Studio or llama.cpp, or a hosted one.

## Setting it up

The plugin is off by default, and you turn it on once per vault.

1. In **Settings → Plugins**, turn on **Enable in this vault** for the plugin.
2. In **Settings → Plugins → Handwriting recognition (OpenAI-compatible)**,
   under **Model server**, enter the **Server URL**. It is the address before
   `/chat/completions`, such as `http://localhost:11434/v1` for Ollama.
3. Enter a **Model** that reads images, such as `qwen2.5vl`.
4. Enter an **API key** if the server needs one.

The plugin then reads every page that has no current text, in all your
handwritten notes. After that it reads a page 5 seconds after you stop writing
on it, and only when its strokes have changed.

In the browser, the server must allow the app's origin (CORS), and an app
served over HTTPS reaches only HTTPS servers or one on the same computer.

## What leaves your device

The image of each changed page goes to the server URL, and nowhere else. The
recognized text is stored in the note and syncs with it.

The API key stays on this device. The desktop and Android apps encrypt it with
a key from the system keystore, so on Linux saving it needs a Secret Service
provider such as GNOME Keyring or KeePassXC. Backups leave the key out, so
enter it again after restoring one.

## Use one device

Enter the server on one device only, or set **Recognizer on this device** to
**None** on the others. Two devices that both recognize can read the same page
before the first result syncs, which sends it to the server twice.

## Seeing and removing the text

- **Ink settings → Recognized text** in a handwritten note's toolbar shows
  each page's text and whether it is current, outdated or not read yet.
- **Background work** in this plugin's settings shows pages waiting to be read
  and pages that failed, with the error the server returned and a **Retry**
  button.
- **Remove recognized text** under **Settings → Data & Backup → Search**
  deletes the text from every handwritten note you can edit, on every device
  the notes sync to. A device that still has recognition on reads the pages
  again. It also stops this device from reading pages until you pick this
  plugin again in **Recognizer on this device**, in the same place.

## Turning it off

Disabling the plugin stops its requests at once and drops the pages waiting to
be read. Text it already stored stays in your notes; remove it with **Remove
recognized text**.
