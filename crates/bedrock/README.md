# agent-framework-rust-bedrock

The clients of Amazon Bedrock: chat with the Converse API, and embeddings of the Titan models.

```rust,no_run
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest};
use agent_framework_bedrock::BedrockChatClient;

async fn ask() -> Result<String> {
    // The keys come from `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`.
    let model = "eu.anthropic.claude-sonnet-4-5";
    let client = BedrockChatClient::builder().model(model).region("eu-central-1").build()?;
    let request = ChatRequest::new(vec![Message::user("Hello")], ChatOptions::default());
    Ok(client.respond(request).finish().await?.text())
}
```

## Features

- `reqwest`: the ready way to send requests. On by default.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `bedrock`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#amazon-bedrock) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
