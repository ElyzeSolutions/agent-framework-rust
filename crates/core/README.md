# agent-framework-rust-core

The contracts between the parts of the framework: agents, clients, tools, sessions, middleware, context providers and streams. Each border
is a small trait, so a program can replace each part.

```rust,no_run
use agent_framework_core::types::Result;
use agent_framework_core::{Agent, AgentExt, Tool};
use futures_util::StreamExt as _;
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
struct Place {
    /// The name of the city.
    city: String,
}

/// The model reads the name, the description and the schema of the arguments.
fn weather() -> Tool {
    Tool::new("get_weather", "Get the weather.", async |place: Place| {
        format!("The weather in {} is sunny.", place.city)
    })
}

/// Shows an answer while it arrives.
async fn show(agent: &dyn Agent) -> Result<()> {
    let mut updates = agent.run("Is it sunny in Basel?").stream();
    while let Some(update) = updates.next().await {
        print!("{}", update?.text());
    }
    Ok(())
}
```

## Features

- `schema`: the schema of tool arguments and structured answers from a Rust type. On by default.

## Crates of others

Types of these crates are in the interface. Use them from here, then your program needs no second version. A new major version of one of
them comes only with a new version of this package that can break your code.

- `schemars` 1: `agent_framework_core::schemars`, with the feature `schema`.
- `serde_json` 1: `agent_framework_core::serde_json`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust), which always has this part inside.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#agent-session-and-stream) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
