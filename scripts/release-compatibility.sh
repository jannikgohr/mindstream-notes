#!/usr/bin/env bash
# Check compatibility.json for the release of version $1 (`0.5.0` or `v0.5.0`)
# and print the keys the updater manifest carries, as one line of JSON.
# Docs: docs/internal/releasing.md.
set -euo pipefail

fail() {
  echo "::error::compatibility.json: $1 See docs/internal/releasing.md." >&2
  exit 1
}

version=${1#v}
version=${version%%-*}
file=compatibility.json
semver='^[0-9]+\.[0-9]+\.[0-9]+$'

[[ $version =~ $semver ]] || fail "cannot read the release version from '$1'."
[[ -f $file ]] || fail "the file is missing."
jq -e 'type == "object"' "$file" >/dev/null 2>&1 || fail "the file is not a JSON object."

last=$(jq -r '.last_breaking | strings' "$file")
notes=$(jq -r '.upgrade_notes | strings' "$file")
[[ $last =~ $semver ]] || fail "last_breaking must be a version like 0.5.0, not '$last'."
node -e 'process.exit(new URL(process.argv[1]).protocol === "https:" ? 0 : 1)' "$notes" 2>/dev/null ||
  fail "upgrade_notes must be an https link, not '$notes'."
jq -e '.markers | type == "object"' "$file" >/dev/null || fail "markers is missing."

newer() {
  jq -rn --arg a "$1" --arg b "$2" '[$a, $b] | map(split(".") | map(tonumber)) | .[0] > .[1]'
}

[[ $(newer "$last" "$version") == false ]] || fail "last_breaking $last is newer than the release $version."

# last_breaking never goes back, and a pinned marker that moved since the
# previous release makes this release the breaking one.
if previous_tag=$(git describe --tags --abbrev=0 --match 'v[0-9]*' HEAD^ 2>/dev/null) &&
  previous=$(git show "$previous_tag:$file" 2>/dev/null); then
  was=$(jq -r '.last_breaking' <<<"$previous")
  [[ $(newer "$was" "$last") == false ]] ||
    fail "last_breaking went back from $was to $last. It only ever moves forward."
  if ! jq -e --argjson was "$previous" '.markers == $was.markers' "$file" >/dev/null &&
    [[ $last != "$version" ]]; then
    fail "markers changed since $previous_tag, so this release breaks older apps, but last_breaking is $last. Set it to $version."
  fi
fi

jq -c '{last_breaking, upgrade_notes}' "$file"
