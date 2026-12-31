# agent-framework-rust-hosting-mcp

Agents and workflows as tools of a server of the Model Context Protocol.

```rust,no_run
use agent_framework_core::Agent;
use agent_framework_core::types::Result;
use agent_framework_hosting::{AgentState, Owner};
use agent_framework_hosting_mcp::{AgentMcpServer, AgentMcpTool, McpOwnerRule};

fn server(agent: impl Agent + 'static) -> Result<AgentMcpServer> {
    let tool = AgentMcpTool::builder(AgentState::new(agent)).name("research").build()?;
    // This server talks to one person over standard input and output.
    let me = Owner::new("me")?;
    AgentMcpServer::new([tool], McpOwnerRule::new(move |_| Some(me.clone())))
}
```

## Features

- `axum`: a router for HTTP. On by default.
- `workflows`: a workflow as a tool.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `hosting-mcp`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#agents-behind-a-server) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
