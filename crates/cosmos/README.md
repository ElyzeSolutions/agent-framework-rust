# agent-framework-rust-cosmos

Chat history, memory, checkpoints of workflows and vectors in Azure Cosmos DB.

```rust,no_run
use agent_framework_core::types::Result;
use agent_framework_cosmos::CosmosHistory;

/// `ChatAgent::builder(client).provider(History::new(history()?))`
fn history() -> Result<CosmosHistory> {
    // The address and the key come from `AZURE_COSMOS_ENDPOINT` and `AZURE_COSMOS_KEY`.
    CosmosHistory::builder().database("agents").container("messages").build()
}
```

The memory uses the id of the session when its state has no `user_id`. Set `user_id` from the sign-in, and never from a message. Also use
only ids of sessions that nobody else can choose.

## Features

- `reqwest`: the ready way to send requests. On by default.
- `vectors`: collections of vectors. On by default.
- `checkpoints`: the checkpoints of workflows.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `cosmos`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#azure-cosmos-db-as-a-vector-store) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
