#!/usr/bin/env bash
# Checks that each public crate builds alone: without its default features, and with them. A build of the whole workspace does
# not show a missing feature, because there the crates share their features. Give names to check only these crates.
set -euo pipefail

failed=()
if [ $# -eq 0 ]; then
  # shellcheck disable=SC2046 # A name has no space.
  set -- $(cargo metadata --locked --no-deps --format-version 1 | jq -r '.packages[] | select(.publish != []) | .name')
fi
for name in "$@"; do
  for features in --no-default-features ""; do
    echo "== $name $features"
    # shellcheck disable=SC2086 # An empty text is no argument.
    cargo check --locked --quiet --package "$name" $features || failed+=("$name $features")
  done
done
if [ ${#failed[@]} -gt 0 ]; then
  printf 'failed: %s\n' "${failed[@]}" >&2
  exit 1
fi
