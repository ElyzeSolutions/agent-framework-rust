# agent-framework-rust-foundry

Microsoft Foundry: the models, the agents, the memory, the evaluators and the toolbox of a project.

```rust,no_run
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest};
use agent_framework_foundry::FoundryChatClient;
use agent_framework_transport::TokenCredential;

async fn ask(credential: impl TokenCredential + 'static) -> Result<String> {
    let client = FoundryChatClient::builder()
        .project_endpoint("https://example.services.ai.azure.com/api/projects/travel")
        .model("gpt-5-mini")
        .credential(credential)
        .build()?;
    let request = ChatRequest::new(vec![Message::user("Hello")], ChatOptions::default());
    Ok(client.respond(request).finish().await?.text())
}
```

## Features

- `reqwest`: the ready way to send requests. On by default.
- `toolbox`: tools and skills of a project behind one MCP address. On by default.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `foundry`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#microsoft-foundry) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
