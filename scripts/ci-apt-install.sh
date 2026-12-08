#!/usr/bin/env bash
# apt-get update + install for CI runners. Each request retries and times out
# on its own, and a dpkg lock held by the image's own updater is waited out
# for two minutes. A mirror that is slow rather than down still gets through
# these, so the caller sets the overall limit (timeout-minutes, or the limit
# given to ci-background.sh). Callers allow 15 minutes: a green install takes
# 1-5, but one on a degraded mirror took 14.6 and still finished.
#
#   scripts/ci-apt-install.sh [apt-get install options] <package...>
set -euo pipefail

opts=(
  -o Acquire::Retries=3
  -o Acquire::http::Timeout=30
  -o Acquire::https::Timeout=30
  -o DPkg::Lock::Timeout=120
)
sudo apt-get "${opts[@]}" update
sudo apt-get "${opts[@]}" install -y "$@"
