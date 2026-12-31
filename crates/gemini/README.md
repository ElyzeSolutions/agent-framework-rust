# agent-framework-rust-gemini

The chat and embedding clients of Gemini, with a key or at Vertex AI.

```rust,no_run
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest};
use agent_framework_gemini::GeminiChatClient;

async fn ask() -> Result<String> {
    // The key comes from `GEMINI_API_KEY`.
    let client = GeminiChatClient::builder().model("gemini-2.5-flash").build()?;
    let request = ChatRequest::new(vec![Message::user("Hello")], ChatOptions::default());
    Ok(client.respond(request).finish().await?.text())
}
```

## Features

- `reqwest`: the ready way to send requests. On by default.
- `google-auth`: the sign-in at Vertex AI with the credentials of Google Cloud on this machine. On by default.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `gemini`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#gemini-client) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
