# agent-framework-rust-hosting

What each server around an agent needs: owners, sessions, runs that go on without a reader, events and safe errors. The crates for OpenAI,
MCP and Telegram stand on it.

```rust,no_run
use agent_framework_core::types::Result;
use agent_framework_core::{Agent, Session};
use agent_framework_hosting::{AgentState, Owner};

/// The owner comes from the sign-in of the request, and never from its body.
async fn session(agent: impl Agent + 'static, user: &str) -> Result<()> {
    let state = AgentState::new(agent);
    let owner = Owner::new(user)?;
    drop((state, owner));
    Ok(())
}
```

## Features

- `axum`: the owner of a request, limits of bodies, and events as an answer. On by default.
- `workflows`: `WorkflowState`, a workflow and the checkpoints of its conversations.

## Crates of others

Types of these crates are in the interface. Use them from here, then your program needs no second version. A new major version of one of
them comes only with a new version of this package that can break your code.

- `axum` 0.8: `agent_framework_hosting::axum`, with the feature `axum`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `hosting`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#agents-behind-a-server) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
