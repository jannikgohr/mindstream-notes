# Handwriting recognition

This plugin reads the handwriting on your ink pages and stores it with the
note, so search finds the note by what you wrote. It does not change your
strokes.

It sends each page, as an image of its strokes, to a vision model on a server
you choose. Anything that speaks the OpenAI chat completions API works: a
local server such as Ollama, LM Studio or llama.cpp, or a hosted one.

## Setting it up

1. Enter the **Server URL**, such as `http://localhost:11434/v1` for Ollama.
2. Enter a **Model** that reads images, such as `qwen2.5vl`.
3. Enter an **API key** if the server needs one.

Pages are read a few seconds after you stop writing on them, and existing ink
notes are read once when you set the plugin up. A page is read again only when
its strokes change.

## What leaves your device

The image of each changed page goes to the server URL, and nowhere else. The
recognized text is stored in the note and syncs with it. The API key stays on
this device and is left out of backups.

## Seeing and removing the text

- **Recognized text** in an ink note's menu shows each page's text and whether
  it is current, outdated or not read yet.
- **Background work** in this plugin's settings shows pages waiting to be read
  and pages that failed, with the error the server returned.
- **Remove recognized text** under Settings → Search deletes the text from
  every ink note you can edit and stops this device from reading pages until
  you choose a recognizer again.

## Use one device

Turn recognition on in one place. Two devices that both recognize can read
the same page before the first result syncs, which costs twice.

## Turning it off

Turning the plugin off stops all requests at once and drops the pages waiting
to be read. Text it already stored stays in your notes; remove it with
**Remove recognized text**.
