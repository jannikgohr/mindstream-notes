# {{name}}

A Mindstream Notes plugin, written in TypeScript.

```sh
npm install
npm test           # builds dist/package, then runs test/ against it
npm run check      # finds manifest and export mistakes before you install
```

In the desktop app, click **Install or update from folder…** in
**Settings → Plugins**, pick `dist/package` and approve it for the vault.

- `src/main.ts` is the plugin. Each key passed to `definePlugin` is an export
  the manifest can name.
- `manifest.json` says what the plugin adds to the app and which permissions
  it needs.
- `test/` runs the built component in Node against an in-memory app.

Documentation:
[Writing plugins](https://github.com/jannikgohr/mindstream-notes/blob/main/docs/plugin-development.md).
