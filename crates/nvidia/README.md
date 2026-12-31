# agent-framework-rust-nvidia

The embedding client of NVIDIA NIM, with the service of NVIDIA or a container of your own.

```rust,no_run
use agent_framework_core::embedding::{EmbeddingClientExt, EmbeddingOptions, Vector};
use agent_framework_core::types::Result;
use agent_framework_nvidia::NvidiaEmbeddingClient;

async fn embed(text: &str) -> Result<Vector> {
    // The key comes from `NVIDIA_API_KEY`.
    let client = NvidiaEmbeddingClient::builder().model("nvidia/nv-embed-v1").build()?;
    client.embed_vector(text, &EmbeddingOptions::default()).await
}
```

## Features

- `reqwest`: the ready way to send requests. On by default.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `nvidia`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#cohere-and-nvidia-embeddings) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
