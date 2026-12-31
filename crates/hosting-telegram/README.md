# agent-framework-rust-hosting-telegram

Agents as a bot of Telegram: a server for the webhook, a client of the Bot API, and the functions between both.

```rust
use agent_framework_hosting_telegram::{telegram_chat_id, telegram_command};
use serde_json::json;

let update = json!({"update_id": 1, "message": {"chat": {"id": 5}, "text": "/echo@my_bot hello"}});
assert_eq!(telegram_chat_id(&update), Some(5));
assert_eq!(telegram_command(&update, Some("my_bot")).as_deref(), Some("/echo hello"));
```

## Features

- `axum`: the route of the webhook. On by default.
- `reqwest`: the ready way to send requests. On by default.

## Crates of others

Types of these crates are in the interface. Use them from here, then your program needs no second version. A new major version of one of
them comes only with a new version of this package that can break your code.

- `axum` 0.8: `agent_framework_hosting_telegram::axum`, with the feature `axum`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `hosting-telegram`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#telegram) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
