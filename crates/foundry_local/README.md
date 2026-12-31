# agent-framework-rust-foundry-local

The client of Foundry Local, for models that run on this computer. Without the feature `sdk`, a program gives its own `LocalService`.

```rust,no_run
use std::sync::Arc;

use agent_framework_core::types::{Message, Result};
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest};
use agent_framework_foundry_local::{FoundryLocalClient, LocalService};

async fn ask(service: impl LocalService + 'static) -> Result<String> {
    let client = FoundryLocalClient::builder()
        .model("phi-4-mini")
        .service(Arc::new(service))
        .build()
        .await?;
    let request = ChatRequest::new(vec![Message::user("Hello")], ChatOptions::default());
    Ok(client.respond(request).finish().await?.text())
}
```

## Features

- `reqwest`: the ready way to send requests. On by default.
- `sdk`: the SDK of Microsoft starts the service. It loads a native library of more than 100 MB.

## Crates of others

Types of these crates are in the interface. Use them from here, then your program needs no second version. A new major version of one of
them comes only with a new version of this package that can break your code.

- `foundry-local-sdk` 2: `agent_framework_foundry_local::foundry_local_sdk`, with the feature `sdk`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `foundry-local`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#foundry-local-client) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
