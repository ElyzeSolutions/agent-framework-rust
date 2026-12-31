# agent-framework-rust-engine

The tool loop: it asks a model, runs the tools that the model calls, and asks again until there is an answer. `ChatAgent` uses it. Use it
alone when a program needs the loop without an agent.

```rust,no_run
use agent_framework_core::types::{ChatResponse, Message, Result};
use agent_framework_core::{ChatClient, ChatOptions};
use agent_framework_engine::{LoopConfig, LoopRequest, ToolLoop};

async fn ask(client: impl ChatClient + 'static) -> Result<ChatResponse> {
    let tool_loop = ToolLoop::new(client, LoopConfig::default())?;
    let request = LoopRequest::new(vec![Message::user("Hello")], ChatOptions::default());
    Ok(tool_loop.run(request).finish().await?.response)
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust), which always has this part inside.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#approvals-in-the-tool-loop) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
