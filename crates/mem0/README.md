# agent-framework-rust-mem0

Long-term memory with Mem0: an agent gets what it learned about a person in earlier conversations.

```rust,no_run
use agent_framework_core::types::Result;
use agent_framework_mem0::{Mem0Client, Mem0Provider, MemoryScope};

/// `ChatAgent::builder(client).provider(memory(key, user)?)`
fn memory(key: &str, user: &str) -> Result<Mem0Provider> {
    Ok(Mem0Provider::new(Mem0Client::platform(key)?)
        .store_for(MemoryScope::user(user))
        .search_for(MemoryScope::user(user)))
}
```

With a user and an agent in one scope, Mem0 gets one search for each. The memories of the agent are then not limited to this user, so an
agent for several people must not keep private facts under its own name.

## Features

- `reqwest`: the ready way to send requests. On by default.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `mem0`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#mem0) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
