# agent-framework-rust-devui

A screen for developers: run agents and workflows on your own computer and see each event. It is a tool for one developer and not a server
for users.

```rust,no_run
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Result;
use agent_framework_devui::DevUi;

async fn show(agent: ChatAgent) -> Result<()> {
    DevUi::new().agent(agent).open_browser(true).build()?.serve_until_ctrl_c().await
}
```

## Features

- `ui`: the web files of the screen, made by Microsoft. On by default.
- `declarative`: agents and workflows from YAML files. On by default.
- `cli`: the program `devui`, which shows the definitions of a folder: `cargo install agent-framework-rust-devui`. On by default.

## Features

- `cli`: the program `devui`. On by default.
- `declarative`: agents and workflows from YAML files. On by default.
- `http`: the ready way to another screen, to a dashboard and to the service of OpenAI, with TLS. On by default. Without it the program
  brings a transport for each one.
- `ui`: the files of the screen. On by default.

## Crates of others

Types of these crates are in the interface. Use them from here, then your program needs no second version. A new major version of one of
them comes only with a new version of this package that can break your code.

- `axum` 0.8: `agent_framework_devui::axum`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `devui`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#the-screen-for-developers-devui) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
