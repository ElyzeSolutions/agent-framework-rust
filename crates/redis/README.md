# agent-framework-rust-redis

Redis and Valkey: a chat history, a memory with a search for words and meanings, and a vector store.

```rust,no_run
use agent_framework_redis::{RedisConnection, RedisHistory, RedisSettings};
use agent_framework_types::Result;

/// `ChatAgent::builder(client).provider(History::new(history()?))`
fn history() -> Result<RedisHistory> {
    // The variable `REDIS_URL`, or the server on this machine.
    let redis = RedisConnection::new(&RedisSettings::from_environment()?)?;
    RedisHistory::builder(redis).application_id("shop").max_messages(200).build()
}
```

An address with `redis://` has no TLS, so the password and the messages go over the network in the clear. Use `rediss://` for each server
on another machine.

## Features

- `vectors`: the vector store. On by default.

## Crates of others

Types of these crates are in the interface. Use them from here, then your program needs no second version. A new major version of one of
them comes only with a new version of this package that can break your code.

- `redis` 1: `agent_framework_redis::redis`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `redis`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#redis) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
