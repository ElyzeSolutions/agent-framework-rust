# agent-framework-rust-clients

Layers around a model client: a cache of answers, routing, another client after a failure, images for every model, smaller requests and a
selection of tools. Each layer is a model client too. There are also layers around a client for closed questions (decisions), whose answers become a value of
your own Rust type.

```rust,no_run
use std::sync::Arc;

use agent_framework_clients::{CacheScope, ChatLayers, MemoryStore};
use agent_framework_core::ChatClient;

fn layers(client: impl ChatClient + 'static) -> Arc<dyn ChatClient> {
    client
        .layers()
        .configure(|options| options.temperature = Some(0.0))
        .cached(MemoryStore::new(10_000_000), CacheScope::everyone())
        .build()
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `clients`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#layers-around-a-model-client) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
