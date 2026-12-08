`icon-source.svg` is the source of every app icon. Regenerate them with:

```sh
pnpm tauri icon src-tauri/icons/icon-source.svg
```

With `src-tauri/gen/android` present, that writes the Android icons there and
leaves `android/` here untouched. Copy the `mipmap-*` PNGs across so both match.

The web build uses copies the command does not write: `static/favicon.ico`
is `icon.ico`, `static/app-logo.png` is `icon.png` scaled to 64 x 64, and
`static/icons/icon-512.png` and `icon-192.png` are `icon.png` at 512 and
192 px. The installed web app's maskable icons and `apple-touch-icon.png` are
`icon-maskable.svg` rendered at 512, 192 and 180 px: the tile fills the
square, which Android and iOS round themselves, and the drawing shrinks to
78 % to stay inside the circle Android may cut it to.

The tray's monochrome icons live in `tray/`.
