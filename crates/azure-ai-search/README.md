# agent-framework-rust-azure-ai-search

Azure AI Search as a vector store, and context for an agent from an index or a knowledge base.

```rust,no_run
use agent_framework_azure_ai_search::{AzureSearchSettings, AzureSearchStore, SearchConnection};
use agent_framework_types::Result;
use agent_framework_vectors::{Collection, Definition, Field, FieldType, Search};
use serde_json::Value;

async fn find(near: Vec<f32>) -> Result<Vec<Value>> {
    // The address and the key come from `AZURE_SEARCH_ENDPOINT` and `AZURE_SEARCH_API_KEY`.
    let settings = AzureSearchSettings::from_environment()?;
    let store = AzureSearchStore::new(SearchConnection::with_key(&settings)?);
    let definition = Definition::new([
        Field::key("id", FieldType::Uuid),
        Field::data("text", FieldType::Text),
        Field::vector("vector", 1536),
    ])?;
    let notes = Collection::<Value>::open(&store, "notes", definition)?;
    notes.ensure_exists().await?;
    let found = notes.search(Search::vector(near).top(3)).await?;
    Ok(found.collect().await?.into_iter().map(|found| found.record).collect())
}
```

## Features

- `reqwest`: the ready way to send requests. On by default.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `azure-ai-search`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#azure-ai-search) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
