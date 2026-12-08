#!/usr/bin/env bash
# Print the apt packages Playwright's browsers still need on this runner, so
# CI installs them through .github/actions/apt-install and its .deb cache
# instead of `playwright install --with-deps`. Needs `pnpm install` first.
#
#   scripts/ci-playwright-deps.sh <browser...>
set -euo pipefail

# --dry-run exits non-zero while anything is missing; the list is the output.
report="$(pnpm exec playwright install-deps --dry-run "$@" 2>&1 || true)"
awk '/^Missing system dependencies/ { listing = 1; next } listing && /^  [^ ]/ { print $1 }' <<< "$report" | xargs
