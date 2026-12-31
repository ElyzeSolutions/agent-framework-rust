# agent-framework-rust-opentelemetry

Brings the spans, the measurements and the messages of the framework to OpenTelemetry. The program chooses the SDK and the exporters. For a
ready set-up, use `agent-framework-rust-exporters`.

```rust,no_run
use std::sync::Arc;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_opentelemetry::OpenTelemetrySink;
use opentelemetry::metrics::MeterProvider;

fn measure(metrics: &dyn MeterProvider) {
    let sink = OpenTelemetrySink::new().with_metrics(metrics);
    Telemetry::process().set_sink(Arc::new(sink));
}
```

## Crates of others

Types of these crates are in the interface. Use them from here, then your program needs no second version. A new major version of one of
them comes only with a new version of this package that can break your code.

- `opentelemetry` 0.33: `agent_framework_opentelemetry::opentelemetry`.
- `tracing-subscriber` 0.3: `agent_framework_opentelemetry::tracing_subscriber`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `opentelemetry`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#telemetry) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
