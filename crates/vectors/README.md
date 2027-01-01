# agent-framework-rust-vectors

Collections of records with vectors, filters as data, and search as a tool for a model. A store in memory is here, and the stores for
databases are in their own crates.

```rust,no_run
use agent_framework_vectors::InMemoryStore;
use agent_framework_types::Result;
use agent_framework_vectors::{Collection, Definition, Field, FieldType, Search};
use serde_json::Value;

async fn find(near: Vec<f32>) -> Result<Vec<Value>> {
    let store = InMemoryStore::new();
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

A filter of the tool `upsert` checks only the new record, and not the one that it replaces. A model that knows the key of another record
can write over it. So the filter is no wall between tenants: give each one its own collection, or begin each key with the tenant.

## Features

- `http`: the parts for the author of a store over HTTP.
- `conformance`: the tests that each store runs.
- `testing`: a service for the tests of a store.

## Crates of others

Types of these crates are in the interface. Use them from here, then your program needs no second version. A new major version of one of
them comes only with a new version of this package that can break your code.

- `uuid` 1: `agent_framework_vectors::uuid`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `vectors`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#vector-stores) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
