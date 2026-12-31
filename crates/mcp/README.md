# agent-framework-rust-mcp

Tools, prompts, skills, sampling and questions of servers of the Model Context Protocol, over HTTP and as child processes.

```rust,no_run
use agent_framework_core::types::Result;
use agent_framework_mcp::{ApprovalLists, McpServer};

/// `ChatAgent::builder(client).tool_source(docs()?)`
fn docs() -> Result<McpServer> {
    McpServer::http("docs", "https://mcp.example.com/mcp")
        .approval(ApprovalLists::new().never(["search"]).default_needs_approval(true))
        .build()
}
```

## Features

- `skills`: the skills of a server. On by default.
- `oauth`: the complete sign-in of a person at the authorization server of an MCP server.

## Logs

The library `rmcp` writes whole messages of a server at the level `trace`, and some at `debug`: arguments, results, and links with a code
for a sign-in. Keep the target `rmcp` at `info` in production, for example with `RUST_LOG=debug,rmcp=info`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `mcp`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#mcp-servers) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
