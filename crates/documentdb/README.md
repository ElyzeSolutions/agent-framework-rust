# agent-framework-rust-documentdb

Azure DocumentDB as a vector store.

```rust,no_run
use agent_framework_documentdb::{DocumentDbSettings, DocumentDbStore};
use agent_framework_types::Result;
use agent_framework_vectors::{Collection, Definition, Field, FieldType, Search};
use serde_json::Value;

async fn find(near: Vec<f32>) -> Result<Vec<Value>> {
    let store = DocumentDbStore::connect(&DocumentDbSettings::from_environment()?).await?;
    let definition = Definition::new([
        Field::key("id", FieldType::Text),
        Field::data("text", FieldType::Text),
        Field::vector("vector", 1536),
    ])?;
    let notes = Collection::<Value>::open(&store, "notes", definition)?;
    notes.ensure_exists().await?;
    let found = notes.search(Search::vector(near).top(3)).await?;
    Ok(found.collect().await?.into_iter().map(|found| found.record).collect())
}
```

## Crates of others

Types of these crates are in the interface. Use them from here, then your program needs no second version. A new major version of one of
them comes only with a new version of this package that can break your code.

- `mongodb` 3: `agent_framework_documentdb::mongodb`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `documentdb`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#azure-documentdb) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
