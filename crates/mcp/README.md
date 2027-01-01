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

Without `approval`, no tool of a server needs an approval, as in Python. So name a rule for each server whose tools change something.

## Features

- `http`: servers behind an address, with an HTTP client and TLS. On by default. Without it there are servers that run as a child process,
  and connections of the program.
- `skills`: skills of servers. On by default.
- `oauth`: the complete sign-in of a person at the authorization server of an MCP server. With `http`.

## Crates of others

Types of these crates are in the interface. Use them from here, then your program needs no second version. A new major version of one of
them comes only with a new version of this package that can break your code.

- `http` 1: `agent_framework_mcp::http`.
- `reqwest` 0.13: `agent_framework_mcp::reqwest`, with the feature `http`.

## Logs

The library `rmcp` writes whole messages of a server at the level `trace`, and some at `debug`: arguments, results, and links with a code
for a sign-in. Keep the target `rmcp` at `info` in production, for example with `RUST_LOG=debug,rmcp=info`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `mcp`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#mcp-servers) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
