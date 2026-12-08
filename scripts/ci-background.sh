#!/usr/bin/env bash
# Run a CI setup command in the background so later steps of the same job
# overlap it, then wait for it and fail with its status. The command is
# stopped once it runs past its time limit (a `timeout` duration such as 10m),
# so a stuck download fails the job instead of holding it until the job limit.
#
#   scripts/ci-background.sh start <name> <time limit> <command...>
#   scripts/ci-background.sh wait <name>
set -euo pipefail

dir="${RUNNER_TEMP:?}/ci-background"
name="$2"

case "$1" in
  start)
    limit="$3"
    shift 3
    mkdir -p "$dir"
    echo "$limit" > "$dir/$name.limit"
    # Detached from the step's output: the runner waits for every holder of
    # that pipe to close it before it ends the step.
    (
      set +e
      timeout --kill-after=30s "$limit" "$@" > "$dir/$name.log" 2>&1
      echo $? > "$dir/$name.status"
    ) < /dev/null > /dev/null 2>&1 &
    echo $! > "$dir/$name.pid"
    ;;
  wait)
    tail --pid="$(cat "$dir/$name.pid")" -f /dev/null
    cat "$dir/$name.log"
    status="$(cat "$dir/$name.status")"
    # 124: stopped by the limit. 137: it ignored that and was killed.
    if [ "$status" = 124 ] || [ "$status" = 137 ]; then
      echo "::error::$name ran past its $(cat "$dir/$name.limit") limit and was stopped"
    fi
    exit "$status"
    ;;
  *)
    echo "usage: $0 start <name> <time limit> <command...> | wait <name>" >&2
    exit 2
    ;;
esac
