# agent-framework-rust-openai

The clients of the OpenAI APIs: Responses, Chat Completions, Embeddings and Decisions, at OpenAI, at Azure OpenAI and at other services
with the same APIs.

```rust,no_run
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest};
use agent_framework_openai::client::OpenAiChatClient;

async fn ask() -> Result<String> {
    // The key comes from `OPENAI_API_KEY`, and the model from `OPENAI_CHAT_MODEL`.
    let client = OpenAiChatClient::from_environment()?;
    let request = ChatRequest::new(vec![Message::user("Hello")], ChatOptions::default());
    Ok(client.respond(request).finish().await?.text())
}
```

## Features

- `reqwest`: the ready way to send requests. On by default.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `openai`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#openai-client) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
