# agent-framework-rust-contentunderstanding

Reads documents, images, sound and videos with Azure Content Understanding, and gives any model their text and their fields.

```rust,no_run
use agent_framework_contentunderstanding::{
    ContentUnderstandingClient, ContentUnderstandingProvider,
};
use agent_framework_core::types::Result;
use agent_framework_transport::TokenCredential;

/// `ChatAgent::builder(client).provider(files(credential)?)`
fn files(credential: impl TokenCredential + 'static) -> Result<ContentUnderstandingProvider> {
    let address = "https://example.services.ai.azure.com";
    let client = ContentUnderstandingClient::with_token(address, credential)?;
    Ok(ContentUnderstandingProvider::new(client))
}
```

With a file search, the texts of the files go into one vector store. All who search the same store can find them, so give each person or
each tenant a store of its own.

## Features

- `reqwest`: the ready way to send requests. On by default.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `contentunderstanding`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#azure-content-understanding) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
