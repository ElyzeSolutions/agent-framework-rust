#!/usr/bin/env bash
# Prints all features of all crates for `cargo ... --workspace --features`, without the virtual machines of Hyperlight: their build needs
# more than usual (docs/hyperlight.md). `--all-features` would bring them, also through the package `agent-framework-rust`.
set -euo pipefail

cargo metadata --locked --no-deps --format-version 1 | jq -r '
  [.packages[] | .name as $name | .features | keys[] | "\($name)/\(.)"]
  - ["agent-framework-rust-hyperlight/wasm", "agent-framework-rust/hyperlight-wasm"]
  | join(",")'
