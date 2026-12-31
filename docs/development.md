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
```

[releasing.md](releasing.md) explains a release and the parts of a new crate.

## Rules for the code

- One job for each module. No source file above 500 lines.
- Public items have a short description in simple English.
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

### What ran against the real thing

No test calls a model of a provider. The clients, and the agents of other programs (Claude Code, GitHub Copilot, Copilot Studio), are
tested with prepared answers. [parity/results](../parity/results) has the runs that somebody saved: PostgreSQL 17, SQL Server 2025, Oracle
Database 23 Free, PowerShell 7.5 on macOS, and the emulator of Azure Cosmos DB.

These have a test for the real server, and no saved run yet: Azure AI Search, Azure Blob Storage (Azurite), Azure DocumentDB, Azure
Functions, the Durable Task Scheduler (emulator), MongoDB Atlas, Qdrant and Redis. The tests of DuckDB run with its feature `driver`.

### Never proven for real

| What | Test | What is missing |
| --- | --- | --- |
| Vector search in Azure Cosmos DB | `agent-framework-rust-cosmos`: `vectors::a_real_account_follows_the_contract` | A real account. On 31 December 2026 the emulator refused each index of vectors but `diskANN`, so the test failed there. |
| The end of a process and its children on Windows with `taskkill` | `agent-framework-rust-tools`: both tests in `test_shell_killtree::windows` | A run on Windows. The other machines do not even compile them. Start the workflow `Windows` with `tools`. |

Remove a line when the test passed.
