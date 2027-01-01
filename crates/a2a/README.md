# agent-framework-rust-a2a

Agents on other machines over the A2A protocol (Agent to Agent), and a server that offers an agent to others.

```rust,no_run
use agent_framework_a2a::A2AAgent;
use agent_framework_core::types::Result;
use agent_framework_core::{AgentExt, Session};

async fn ask() -> Result<String> {
    let agent = A2AAgent::builder().url("https://agents.example/guide").build().await?;
    let session = Session::new();
    let answer = agent.run("What is the capital of France?").session(&session).await?;
    Ok(answer.text())
}
```

The additional properties of a content go to the caller as metadata of the artifact. So an agent must not write internal values there.

## Features

- `client`: the agent on another machine. On by default.
- `server`: `A2AServer`, with routes for `axum`. On by default.
- `hosting`: the conversions for a server of your own. On by default.
- `workflows`: the same for a workflow.

## Crates of others

Types of these crates are in the interface. Use them from here, then your program needs no second version. A new major version of one of
them comes only with a new version of this package that can break your code.

- `a2a-lf` 0.4: `agent_framework_a2a::protocol`.
- `a2a-client-lf` 0.3: `agent_framework_a2a::transport`, with the feature `client`.
- `a2a-server-lf` 0.6: `agent_framework_a2a::server`, with the feature `server`.
- `axum` 0.8: `agent_framework_a2a::axum`, with the feature `server`.
- `reqwest` 0.13: `agent_framework_a2a::reqwest`, with the feature `client`.

## Logs

The library `a2a-client-lf` writes whole messages at the level `debug`, with the address of the agent and its query. Keep its targets
at `info` in production, for example with `RUST_LOG=debug,a2a_client=info`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `a2a`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#a2a-protocol) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
