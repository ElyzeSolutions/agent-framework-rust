# Development guide

## Build and check

```bash
cargo fmt --check
cargo clippy --locked --workspace --exclude agent-framework-rust-hyperlight --all-targets --all-features -- -D warnings
cargo clippy --locked -p agent-framework-rust-hyperlight --all-targets -- -D warnings
cargo test --locked
```

`rust-toolchain.toml` names the Rust version. The checks of all features need the library of DuckDB and load the SDK of Foundry Local.
The feature `wasm` of Hyperlight is not in them, because it needs a build of its own: [hyperlight.md](hyperlight.md).

```bash
.github/features.sh agent-framework-rust-openai    # one crate alone, without and with its default features; without a name: each crate
cargo deny check                                   # licences and known problems of the crates of others
cargo deny --manifest-path crates/hyperlight/Cargo.toml check    # the same for the virtual machines of Hyperlight
```

The two checks of the crates of others have two lists, `deny.toml` and `crates/hyperlight/deny.toml`. An exception for Hyperlight belongs only
into its own list, so that the same problem is an error in every other crate.

[releasing.md](releasing.md) explains a release and the parts of a new crate.

## Rules for the code

- One job for each module. No source file above 500 lines.
- Public items have a short description in simple English.
- A struct that a program fills in has `Default` and open fields, and each example ends with `..Default::default()`, so that a new field
  breaks nobody. Every other public struct is `#[non_exhaustive]` with a constructor, and so is every enum that can grow. A thing that
  is complete by its meaning, for example a range or a size, stays open.
- Library code does not panic. `Cargo.toml` has the lints that check this.
- A new dependency needs a reason in the pull request.
- A client gets its TLS library only with the feature `reqwest`. A driver, a server or an exporter has a feature or a crate of its own.
- The tests need `agent-framework-rust-testkit`, which is not on crates.io. So they are in the repository and not in the packages.

## Tests

A test that comes from Microsoft keeps its name. The file `packages/core/tests/core/test_tools.py` becomes the module
`test_tools` in the test target `core`, a Python class becomes a module, and the function keeps its name.
[parity/README.md](../parity/README.md) explains the report that compares both lists.

A test that needs a real service has `#[ignore = "needs ..."]`, and no check runs it. Whoever runs one saves the result in
[parity/results](../parity/README.md#tests-by-hand).

### Never proven for real

| What | Test | What is missing |
| --- | --- | --- |
| Vector search in Azure Cosmos DB | `agent-framework-rust-cosmos`: `vectors::a_real_account_follows_the_contract` | A real account. On 31 December 2026 the emulator refused each index of vectors but `diskANN`, so the test failed there. |
| The end of a process and its children on Windows with `taskkill` | `agent-framework-rust-tools`: both tests in `test_shell_killtree::windows` | A run on Windows. The other machines do not even compile them. Start the workflow `Windows` with `tools`. |

Remove a line when the test passed.
