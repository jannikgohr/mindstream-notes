# Custom themes

The app's colours come from a theme preset. **Theme preset** in **Settings →
Appearance → Theme** offers five: Slate & Indigo (the default), Apollo, Paper &
Teal, Warm and Forest. Each has a light and a dark version, and **Mode** picks
which one you see: **Light**, **Dark** or **Match system**. The preset and the
mode apply to every vault on this device.

## Making your own preset

1. Select the preset closest to what you want.
2. Open **Import or edit a preset** and choose **Show preset JSON**. The box
   fills with that preset.
3. Give it a new `id` and `name`, change the colours, and choose **Save
   preset**.

The app saves the preset on this device and switches to it. Saving again with
the same `id` replaces it. To share a preset, copy its JSON and paste it into
the box on the other device.

**Remove preset** deletes the selected custom preset. The app then shows Slate &
Indigo but keeps your choice, so saving a preset with that `id` again brings it
back.

A device holds up to 64 custom presets. A backup carries them to another device
only when its restore has the box that starts **Also import shared device
preferences, custom themes** ticked. See [Backup and
restore](backup-and-restore.md#restore-this-vault). In the browser, custom
presets live in the site's storage, and a backup made there does not hold them.

## The preset format

A preset has these five fields and no others:

```jsonc
{
  "version": 1,
  "id": "my-theme",
  "name": "My theme",
  "light": {
    "surface-0": [0.955, 0.008, 195]
    // … the other colours
  },
  "dark": {
    "surface-0": [0.175, 0.024, 266]
    // … the other colours
  }
}
```

- `version` is `1`.
- `id` starts with a lowercase letter and holds only lowercase letters, digits
  and hyphens, up to 64 characters. The built-in presets use `default`, `warm`,
  `forest` and IDs starting with `builtin:`, so yours can't.
- `name` is what the list shows, up to 160 bytes.
- The pasted JSON is at most 16 KiB.

### Colours

Every colour is an OKLCH triple `[L, C, H]`: lightness from 0 to 1, chroma from
0 to 0.4, and hue from 0 to 360. Both `light` and `dark` need these twelve:

| Colours                                   | Used for                                                    |
| ----------------------------------------- | ----------------------------------------------------------- |
| `surface-0` to `surface-3`                | Backgrounds, from the window frame up to panels and dialogs |
| `border-subtle`, `border-strong`          | Dividers and outlines                                       |
| `foreground`, `muted-foreground`          | Normal and secondary text                                   |
| `primary`, `primary-foreground`           | Neutral buttons and their text                              |
| `accent-brand`, `accent-brand-foreground` | The accent colour, and text on it                           |

The accent marks links, note links, mentions, selected text and active items.

A palette can also set eight named colours, `named-red`, `named-orange`,
`named-amber`, `named-green`, `named-teal`, `named-blue`, `named-violet` and
`named-pink`, plus `named-foreground` for text on them. They colour vault tiles,
folder icons, the icons of each kind of note, and groups in the graph. Set all
nine or none. Without them the app uses Slate & Indigo's.

Status colours, search and change highlights, shadows, corner radius, and pen
and highlighter colours are the same in every preset.

### What the app checks

**Save preset** refuses a preset that breaks any of these rules, in either
palette:

- Each surface is lighter than the one before, from `surface-0` to
  `surface-3`.
- `foreground` and `muted-foreground` reach a contrast of at least 4.5 against
  every surface.
- `primary-foreground` reaches 4.5 against `primary`, and
  `accent-brand-foreground` against `accent-brand`.
- `accent-brand` reaches 3 against every surface.
- `border-subtle` reaches 1.1 and `border-strong` 1.25 against every surface.
- Each named colour reaches 4.5 against `named-foreground` and 3 against every
  surface.
