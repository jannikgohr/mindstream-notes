# Demo notes

The example notes setup adds to a new vault when someone picks "Welcome notes".
The build picks up every file here; nothing else needs registering.

## Layout

```text
src/lib/onboarding/demo-notes/
  <slug>/
    en.md
    de.md
```

- `<slug>`: lowercase letters, digits and `-`. The `welcome` note comes first,
  followed by the others in slug order. The first note opens when setup finishes.
- `<lang>`: an app language. Every note needs `en.md`, which a language without
  its own file falls back to. The tests ask for a file in every app language.
- Each file starts with front matter holding only the title:

```markdown
---
title: Welcome to Mindstream
---

# Welcome to Mindstream
```

## Rules

- **Plain Markdown only**: headings, paragraphs, emphasis, links, lists,
  quotes, code and tables. No images, math or HTML. An app version that doesn't
  know a node deletes it, and that deletion syncs.
- **No user-specific content.** The text is the same for everyone, so it can't
  show someone's shortcuts or name.

## Linking notes

Use `[Link text](demo:<slug>)` to link to another demo note. Setup resolves the
target in the chosen language, with the usual English fallback, then stores a
normal ID-based note link. Renaming the target later leaves the link working.
Only Markdown links are resolved; text inside code stays as written.

Links must lead to an existing note. Setup gives every note its id before it
renders any of them, so notes can link to each other in both directions.

## Changing a note

Edit the file. Vaults set up from then on get the new text. A welcome note is
an ordinary note once setup has added it, so nothing updates the copies that
exist, and two devices that each add the notes hold two sets after a sync.

`pnpm test -- src/lib/onboarding/demo-notes.test.ts` checks every file: the
layout, the languages, the allowed nodes, and that opening the note in the
editor changes nothing.
