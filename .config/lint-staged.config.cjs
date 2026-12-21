module.exports = {
  '*.{js,ts,mjs,cjs,svelte,json,html,css,md}': [
    'prettier --check --config .config/prettier/.prettierrc.json --ignore-path .config/prettier/.prettierignore'
  ],
  // Theme guardrail — see docs/internal/theming.md. Runs on the staged files only, so
  // a commit that reintroduces a raw palette utility or colour literal fails
  // here rather than in CI.
  'src/**/*.{svelte,css,ts}': ['node src-tauri/scripts/lint-theme.mjs'],
  // Bundles are checked against each other, so the lint reads every bundle
  // itself instead of taking the staged file names.
  '{src/lib/settings/i18n/*.json,plugins/*/manifest.json,src-tauri/scripts/i18n-identical.json,src-tauri/scripts/lint-i18n.mjs}':
    () => 'node src-tauri/scripts/lint-i18n.mjs'
};
