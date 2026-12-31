# agent-framework-rust-ag-ui

The AG-UI protocol: an agent for a user interface, and the client of such an agent.

```rust,no_run
use agent_framework_ag_ui::{AgUiAgent, Endpoint, Refusal, RequestFacts};
use agent_framework_core::{Agent, types::Result};
use http::StatusCode;

/// A layer of the program checked the sign-in and left this.
#[derive(Clone)]
struct Person(String);

fn endpoint(agent: impl Agent + 'static) -> Result<Endpoint> {
    Endpoint::builder(AgUiAgent::new(agent))
        .scope(|caller| async move {
            match caller.parts.extensions.get::<Person>() {
                Some(Person(id)) => Ok(RequestFacts::scoped(id)),
                None => Err(Refusal::new(StatusCode::UNAUTHORIZED, "Sign in first.")),
            }
        })
        .build()
}
```

## Features

- `reqwest`: the client brings its own way to send requests. On by default.
- `axum`: `Endpoint::route` gives a route for a router.

## Crates of others

Types of these crates are in the interface. Use them from here, then your program needs no second version. A new major version of one of
them comes only with a new version of this package that can break your code.

- `axum` 0.8: `agent_framework_ag_ui::axum`, with the feature `axum`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `ag-ui`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#ag-ui) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
