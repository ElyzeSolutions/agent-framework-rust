# agent-framework-rust-claude

The Claude Code program on this computer as an agent, with the tools and the approvals of the framework.

```rust,no_run
use agent_framework_claude::ClaudeAgent;
use agent_framework_core::types::Result;
use agent_framework_core::{AgentExt, Session};

async fn ask() -> Result<String> {
    let agent = ClaudeAgent::builder()
        .instructions("You are a helpful assistant.")
        .built_in_tools(["Read", "Glob"])
        .build()?;
    let session = Session::new();
    let answer = agent.run("What is in this folder?").session(&session).await?;
    Ok(answer.text())
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `claude`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#claude-agent) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
