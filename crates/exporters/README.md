# agent-framework-rust-exporters

Sets up OpenTelemetry with OTLP, the console, the resource and the views, from the usual variables.

```rust,no_run
use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::Result;
use agent_framework_exporters::Setup;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;

async fn work() -> Result<()> {
    // Reads `OTEL_EXPORTER_OTLP_ENDPOINT` and the other variables.
    let exporters = Setup::new().service_name("travel-desk").start(Telemetry::process())?;
    tracing_subscriber::registry().with(exporters.layer()).init();
    // The program works here.
    exporters.shutdown().await
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `exporters`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#telemetry) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
