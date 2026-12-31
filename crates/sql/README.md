# agent-framework-rust-sql

What the vector stores for SQL databases share. A program uses one of the store crates, for example `agent-framework-rust-postgres`. This
crate is for the author of a store for another database.

```rust,no_run
use std::sync::Arc;

use agent_framework_sql::{Database, Dialect, SqlStore};

/// A dialect has what is different in one database, and `Database` is the driver.
fn store(dialect: impl Dialect, database: Arc<dyn Database>) -> SqlStore {
    SqlStore::new(dialect, database)
}
```

## Features

- `testing`: a database for the tests of a store.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust).

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#vector-stores-in-sql-databases) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
