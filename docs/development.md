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

A test that needs a real server has `#[ignore = "needs ..."]`, and no check runs it. This command starts each server in a container with
Docker, runs its tests and saves the results in [parity/results](../parity/README.md#tests-by-hand):

```bash
versus/real-servers.sh           # all of them, one after the other
versus/real-servers.sh redis     # one of them
```

It has Azurite, the emulators of Azure Cosmos DB and of the Durable Task Scheduler, DocumentDB, DuckDB, the Azure Functions host, MongoDB
with Atlas Search, Oracle, PostgreSQL, PowerShell, Qdrant, Redis and SQL Server. PowerShell must be on the machine. SQL Server runs only with
`ACCEPT_EULA=Y`, because its licence needs your word.

### Never proven for real

| What | Test | What somebody needs |
| --- | --- | --- |
| Vector search in Azure Cosmos DB with the indexes `quantizedFlat` (the default) and `flat` | `agent-framework-rust-cosmos`: `vectors::a_real_account_follows_the_contract` | An account with vector search. The emulator refuses each index but `diskANN` with the status 400, and with `diskANN` it does not give the rules for vectors of a container back, so the store refuses the container. |
| Azure AI Search | `agent-framework-rust-azure-ai-search`: `test_conformance`, the ignored test | A search service and its key. There is no emulator. |
| The end of a process and its children on Windows with `taskkill` | `agent-framework-rust-tools`: both tests in `test_shell_killtree::windows` | A run on Windows: start the workflow `Windows` with `tools`. The other machines do not even compile these tests. |
| Folders behind a junction on Windows | `agent-framework-rust-harness`: two tests in `test_harness_file_access::links` | A run on Windows: start the workflow `Windows` with `harness`. |
| The services of Azure behind the emulators, with a sign-in of Microsoft Entra: Storage, DocumentDB, the Durable Task Scheduler and Functions | None | An account of Azure. The emulators have a public key or no sign-in. |

Remove a line when the test passed.

No test calls a real model. By hand, the examples `01_first_agent`, `02_tools`, `03_streaming` and `10_structured_answer` ran against a
model of Azure OpenAI with the Responses API on 31 December 2026: a plain answer, a call of a tool, live updates and a typed answer. The
clients of the other model services have only met prepared answers that follow the documents and the tests of Microsoft.
