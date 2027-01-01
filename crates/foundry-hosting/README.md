# agent-framework-rust-foundry-hosting

The server for agents and workflows that Microsoft Foundry hosts: its routes, its headers, its state store and an end in order. A protocol
from another package says how a caller speaks with the agent.

```rust,no_run
use agent_framework_core::types::Result;
use agent_framework_foundry_hosting::{FoundryServer, Protocol};

async fn serve(protocol: impl Protocol) -> Result<()> {
    FoundryServer::from_environment()?.with(protocol)?.run().await
}
```

## Who can call it

The server has no sign-in, because in the service only the service reaches the container. So `run` listens on all addresses only when
Foundry hosts the agent. Everywhere else only the same machine can call it. For a test in a container of your own, or behind a proxy that
checks the callers, name the address: `server.with_address([0, 0, 0, 0])`.

## Features

- `reqwest`: the ready way to reach the state store of the service. On by default.

## Crates of others

Types of these crates are in the interface. Use them from here, then your program needs no second version. A new major version of one of
them comes only with a new version of this package that can break your code.

- `axum` 0.8: `agent_framework_foundry_hosting::axum`.

## Logs

The library `rmcp` writes whole messages of the servers behind a toolbox at the level `trace`, and some at `debug`: arguments, results, and
links with a code for a sign-in. Keep the target `rmcp` at `info` in production, for example with `RUST_LOG=debug,rmcp=info`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `foundry-hosting`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#microsoft-foundry) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
