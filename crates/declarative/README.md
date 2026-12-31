# agent-framework-rust-declarative

Agents and workflows from YAML. A definition reaches only what the program registered or allowed.

```rust,no_run
use agent_framework_core::types::Result;
use agent_framework_core::{Agent, AgentExt, ChatClient};
use agent_framework_declarative::AgentFactory;

const DEFINITION: &str = "
kind: Prompt
name: Guide
instructions: You are a friendly assistant. Keep your answers brief.
";

async fn ask(client: impl ChatClient + 'static) -> Result<String> {
    let agent = AgentFactory::new().client(client).agent_from_yaml(DEFINITION)?;
    Ok(agent.run("What is the largest city in France?").await?.text())
}
```

## Features

- `mcp`: the ready handler for the action `InvokeMcpTool`. On by default.

## Features

- `http`: the ready clients for HTTP requests and for MCP servers behind an address, with TLS. On by default. Without it the program brings
  its own.
- `mcp`: `DefaultMcpToolHandler`, for the action `InvokeMcpTool`. On by default.

## Crates of others

Types of these crates are in the interface. Use them from here, then your program needs no second version. A new major version of one of
them comes only with a new version of this package that can break your code.

- `reqwest` 0.13: `agent_framework_declarative::reqwest`, with the feature `http`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `declarative`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#agents-and-workflows-from-yaml) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
