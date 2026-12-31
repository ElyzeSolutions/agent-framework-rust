# agent-framework-rust-hosting-openai

Agents behind the APIs of OpenAI: Responses, Conversations and Chat Completions. A program that speaks with OpenAI can then speak with
your agent.

```rust,no_run
use agent_framework_core::Agent;
use agent_framework_hosting::web::{OwnerRule, WebLimits};
use agent_framework_hosting::{AgentState, Owner};
use agent_framework_hosting_openai::responses::ResponsesServer;
use axum::Router;

fn service(agent: impl Agent + 'static) -> Router {
    // This server is for one person. A server for several people finds the owner in the sign-in of the request.
    let owner = OwnerRule::new(|_| Owner::new("me").ok());
    let responses = ResponsesServer::new(AgentState::new(agent));
    Router::new().nest("/v1", responses.router(owner, WebLimits::default()))
}
```

## Features

- `axum`: each part gives a router. On by default.
- `workflows`: a workflow behind the same APIs.

## Crates of others

Types of these crates are in the interface. Use them from here, then your program needs no second version. A new major version of one of
them comes only with a new version of this package that can break your code.

- `axum` 0.8: `agent_framework_hosting_openai::axum`, with the feature `axum`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `hosting-openai`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#agents-behind-a-server) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
