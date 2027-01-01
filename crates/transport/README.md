# agent-framework-rust-transport

How the clients of the framework send their requests. A client writes the body and reads the answer; a `Transport` does everything between:
the address, the credentials, retries and limits. `HttpTransport` is a ready one.

```rust,no_run
use agent_framework_transport::{TokenCredential, token_from};

/// A credential of a function. Clients for Azure ask it for a token before a request.
fn credential() -> impl TokenCredential {
    token_from(|| async { Ok("the token of the program".to_owned()) })
}
```

`HttpTransport` sends to an address with `http://` too, for a server on your own machine. Keys, tokens and texts then go over the network
without protection, so use `https://` for each other server.

## Features

- `reqwest`: `HttpTransport`, which sends with `reqwest` and TLS. On by default.

## Crates of others

Types of these crates are in the interface. Use them from here, then your program needs no second version. A new major version of one of
them comes only with a new version of this package that can break your code.

- `bytes` 1: `agent_framework_transport::bytes`.
- `http` 1: `agent_framework_transport::http`.
- `reqwest` 0.13: `agent_framework_transport::reqwest`, with the feature `reqwest`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust), which always has this part inside.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
