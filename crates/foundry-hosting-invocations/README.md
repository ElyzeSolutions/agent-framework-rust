# agent-framework-rust-foundry-hosting-invocations

The Invocations protocol for agents and workflows that Microsoft Foundry hosts.

```rust,no_run
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Result;
use agent_framework_foundry_hosting::{AgentSource, FoundryServer};
use agent_framework_foundry_hosting_invocations::InvocationsHost;

async fn serve(agent: ChatAgent) -> Result<()> {
    let host = InvocationsHost::new(AgentSource::new(agent)?);
    FoundryServer::from_environment()?.with(host)?.run().await
}
```

## Features

- `reqwest`: the ready way to reach the state store of the service. On by default.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `foundry-hosting-invocations`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#microsoft-foundry) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
