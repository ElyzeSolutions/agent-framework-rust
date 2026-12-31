# agent-framework-rust-azure-storage

Sessions of agents in Azure Blob Storage.

```rust,no_run
use agent_framework_azure_storage::{BlobCredential, BlobSessionStore};
use agent_framework_core::types::Result;
use agent_framework_transport::TokenCredential;

fn store(identity: impl TokenCredential + 'static) -> Result<BlobSessionStore> {
    let address = "https://example.blob.core.windows.net";
    BlobSessionStore::connect(address, "agent-sessions", BlobCredential::token(identity))
}
```

## Features

- `reqwest`: the ready way to send requests. On by default.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `azure-storage`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#sessions-in-azure-blob-storage) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
