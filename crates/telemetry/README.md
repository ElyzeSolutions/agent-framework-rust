# agent-framework-rust-telemetry

Spans, measurements and log lines for agents and model calls, with the names of the conventions of OpenTelemetry for generative AI.
`ChatAgent` uses it by itself. Private texts are only there when the program allows it.

```rust,no_run
use agent_framework_core::ChatClient;
use agent_framework_telemetry::LoggedClient;

/// Writes a log line for each request, for a program that has no place for spans.
fn logged(client: impl ChatClient + 'static) -> LoggedClient {
    LoggedClient::new(client)
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust), which always has this part inside.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#telemetry) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
