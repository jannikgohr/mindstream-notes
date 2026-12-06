#!/usr/bin/env bash
# Run a CI setup command in the background so later steps of the same job
# overlap it, then wait for it and fail with its status.
#
#   scripts/ci-background.sh start <name> <command...>
#   scripts/ci-background.sh wait <name>
set -euo pipefail

dir="${RUNNER_TEMP:?}/ci-background"
name="$2"

case "$1" in
  start)
    shift 2
    mkdir -p "$dir"
    # Detached from the step's output: the runner waits for every holder of
    # that pipe to close it before it ends the step.
    (
      set +e
      "$@" > "$dir/$name.log" 2>&1
      echo $? > "$dir/$name.status"
    ) < /dev/null > /dev/null 2>&1 &
    echo $! > "$dir/$name.pid"
    ;;
  wait)
    tail --pid="$(cat "$dir/$name.pid")" -f /dev/null
    cat "$dir/$name.log"
    exit "$(cat "$dir/$name.status")"
    ;;
  *)
    echo "usage: $0 start <name> <command...> | wait <name>" >&2
    exit 2
    ;;
esac
