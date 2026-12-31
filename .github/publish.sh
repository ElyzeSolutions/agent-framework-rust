#!/usr/bin/env bash
# Shows and uploads the crates whose version crates.io does not have yet. It skips the others, so you can start it again at
# each point. docs/releasing.md explains the steps.
#
#   publish.sh list               one line for each crate: published, missing, or new (no version at all)
#   publish.sh check              fails when a crate is not published in this version
#   publish.sh upload [minutes]   uploads what is missing, and stops without an error after this time
#
# `upload` needs CARGO_REGISTRY_TOKEN. A token of the release workflow cannot make a new crate: set KNOWN_ONLY=1 there.
set -euo pipefail

command=${1:-list}
end=$((SECONDS + ${2:-1440} * 60))

# <state> <crate> <version>
states() {
  cargo metadata --locked --no-deps --format-version 1 |
    jq -r '.packages[] | select(.publish != []) | "\(.name) \(.version)"' |
    while read -r name version; do
      address="https://index.crates.io/${name:0:2}/${name:2:2}/$name"
      status=$(curl --silent --show-error --retry 3 --user-agent "release script" --output "$lines" --write-out '%{http_code}' "$address")
      case $status in
        200) jq -e --arg version "$version" 'select(.vers == $version)' "$lines" > /dev/null && state=published || state=missing ;;
        404) state=new ;;
        *) echo "$address answers with $status" >&2; exit 1 ;;
      esac
      echo "$state $name $version"
    done
}

upload() {
  local now skip state name
  while true; do
    now=$(states)
    if ! grep -qv '^published ' <<< "$now"; then
      echo "Each crate is published."
      return
    fi
    if [ -n "${KNOWN_ONLY:-}" ] && grep '^new ' <<< "$now"; then
      echo "These crates do not exist yet. Their first version needs a token of a person, see docs/releasing.md." >&2
      return 1
    fi
    if [ "$SECONDS" -ge "$end" ]; then
      echo "The time is over. Start it again for the rest."
      return
    fi
    skip=()
    while read -r state name _; do
      [ "$state" != published ] || skip+=(--exclude "$name")
    done <<< "$now"
    # The dry run built each package already. Cargo sorts the crates and waits until the index has them.
    if cargo publish --locked --workspace --no-verify ${skip[@]+"${skip[@]}"} 2>&1 | tee "$output"; then
      continue
    fi
    # crates.io takes a few crates at once, and then one after a time. The others wait here.
    grep -qiE '429|too many|timed out waiting' "$output" || return 1
    sleep 60
  done
}

lines=$(mktemp)
output=$(mktemp)
trap 'rm -f "$lines" "$output"' EXIT

case $command in
  list) states ;;
  check)
    now=$(states)
    if grep -v '^published ' <<< "$now"; then exit 1; fi
    ;;
  upload) upload ;;
  *) echo "usage: publish.sh list | check | upload [minutes]" >&2; exit 2 ;;
esac
