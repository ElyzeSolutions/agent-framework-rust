# agent-framework-rust-agent

Agents and where their conversations are kept: `ChatAgent`, sessions, histories and context providers.

```rust,no_run
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Result;
use agent_framework_core::{AgentExt, ChatClient, Session};

async fn talk(client: impl ChatClient + 'static) -> Result<String> {
    let agent = ChatAgent::builder(client)
        .name("Guide")
        .instructions("You are a friendly assistant. Keep your answers brief.")
        .build()?;
    // The session keeps the conversation.
    let session = Session::new();
    agent.run("My name is Alice.").session(&session).await?;
    let answer = agent.run("What is my name?").session(&session).await?;
    Ok(answer.text())
}
```

Files of sessions and histories get the default rights of the process. On a machine with several users, the folder must be private.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust), which always has this part inside.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#agent-session-and-stream) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
