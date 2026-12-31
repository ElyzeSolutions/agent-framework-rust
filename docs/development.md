# Development guide

## Build and check

```bash
cargo fmt --check
cargo clippy --locked --workspace --exclude agent-framework-rust-hyperlight --all-targets --all-features -- -D warnings
cargo clippy --locked -p agent-framework-rust-hyperlight --all-targets -- -D warnings
cargo test --locked
```

The feature `wasm` of Hyperlight needs a special build: [hyperlight.md](hyperlight.md).

`rust-toolchain.toml` names the Rust version.

## Rules for the code

- One job for each module. No source file above 500 lines.
- Public items have a short description in simple English.
- Library code does not panic. `Cargo.toml` has the lints that check this.
- A new dependency needs a reason in the pull request.

## Tests

A test that comes from Microsoft keeps its name. The file `packages/core/tests/core/test_tools.py` becomes the module
`test_tools` in the test target `core`, a Python class becomes a module, and the function keeps its name.
[parity/README.md](../parity/README.md) explains the report that compares both lists.
