# agent-framework-rust-harness

An agent with more to work with: a todo list, modes, files, notes, agents in the background and standing approvals. Each part also works
alone.

```rust,no_run
use agent_framework_core::types::Result;
use agent_framework_core::{AgentExt, ChatClient, Session};
use agent_framework_harness::HarnessBuilder;

async fn plan(client: impl ChatClient + 'static) -> Result<String> {
    let agent = HarnessBuilder::new(client)
        .agent(|agent| agent.instructions("Help users plan and complete multi-step tasks."))
        .without_file_memory()
        .without_web_search()
        .build()?;
    let session = Session::new();
    Ok(agent.run("Plan a weekend trip to Seattle.").session(&session).await?.text())
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `harness`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#agent-of-the-harness) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
