#!/usr/bin/env bash
# apt-get update + install for CI runners. Each request retries and times out
# on its own, and a dpkg lock held by the image's own updater is waited out
# for two minutes. A mirror that is slow rather than down still gets through
# these, so the caller sets the overall limit (timeout-minutes, or the limit
# given to ci-background.sh). Callers allow 15 minutes: a green install takes
# 1-5, but one on a degraded mirror took 14.6 and still finished.
#
# With APT_DEB_CACHE set (by .github/actions/apt-install), apt keeps its .debs
# in that user-owned directory, which first loses every .deb this install
# would not use or that doesn't match the signed index, so the cache saved
# from it holds just this package set.
#
#   scripts/ci-apt-install.sh [apt-get install options] <package...>
set -euo pipefail

opts=(
  -o Acquire::Retries=3
  -o Acquire::http::Timeout=30
  -o Acquire::https::Timeout=30
  -o DPkg::Lock::Timeout=120
)

# Nothing installed here comes from Microsoft's source, and when it answers
# 403 the whole update fails. The runner images ship it for their own tools.
{ grep -rlF packages.microsoft.com /etc/apt/sources.list.d 2>/dev/null || true; } \
  | xargs -r sudo rm -f

sudo apt-get "${opts[@]}" update

if [ -n "${APT_DEB_CACHE:-}" ]; then
  # Against an empty archive directory, --print-uris lists every .deb the
  # install needs, not only the ones missing from the cache. apt checks only
  # the size of a .deb already in its cache, so check the digest here.
  empty="$(mktemp -d)"
  mkdir "$empty/partial"
  expected="$(sudo apt-get "${opts[@]}" -o Dir::Cache::archives="$empty/" -o Acquire::ForceHash=SHA256 \
    install --print-uris -qq "$@" | awk '{ sub(/^SHA256:/, "", $4); print $4, $2 }')"
  rm -rf "$empty"
  mkdir -p "$APT_DEB_CACHE"
  kept=0
  for deb in "$APT_DEB_CACHE"/*.deb; do
    [ -e "$deb" ] || continue
    if grep -qxF "$(sha256sum < "$deb" | cut -d' ' -f1) ${deb##*/}" <<< "$expected"; then
      kept=$((kept + 1))
    else
      rm -f "$deb"
    fi
  done
  echo "apt cache: $kept of $(grep -c . <<< "$expected" || true) .debs already here"
  # _apt can't reach a directory under the runner's home, so download as root.
  opts+=(-o Dir::Cache::archives="$APT_DEB_CACHE/" -o APT::Sandbox::User=root)
fi

sudo apt-get "${opts[@]}" install -y "$@"
