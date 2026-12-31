# agent-framework-rust-azurefunctions

Durable agents and workflows as an Azure Functions app. The program is a custom handler: the Functions host starts it.

```rust,no_run
use std::error::Error;
use std::sync::Arc;

use agent_framework_azurefunctions::{AppSettings, FunctionApp};
use agent_framework_core::Agent;

async fn serve(agent: Arc<dyn Agent>) -> Result<(), Box<dyn Error>> {
    let mut app = FunctionApp::new(AppSettings::default());
    app.add_agent(agent)?;
    app.serve().await?;
    Ok(())
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `azurefunctions`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#azure-functions) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
