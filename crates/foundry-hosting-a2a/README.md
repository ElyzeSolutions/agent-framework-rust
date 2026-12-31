# agent-framework-rust-foundry-hosting-a2a

The A2A protocol for agents and workflows that Microsoft Foundry hosts.

```rust,no_run
use agent_framework_a2a::protocol::AgentCard;
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Result;
use agent_framework_foundry_hosting::{AgentSource, FoundryServer};
use agent_framework_foundry_hosting_a2a::A2AHost;

async fn serve(agent: ChatAgent, card: AgentCard) -> Result<()> {
    let host = A2AHost::new(AgentSource::new(agent)?, card);
    FoundryServer::from_environment()?.with(host)?.run().await
}
```

## Features

- `reqwest`: the ready way to reach the state store of the service. On by default.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `foundry-hosting-a2a`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#microsoft-foundry) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
