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

`app.add_workflow(make)` adds a workflow, with the routes `workflow/{name}/run`, `workflow/{name}/status/{instanceId}` and
`workflow/{name}/respond/{instanceId}/{requestId}` for the answer of a person. A step gives the person the address with `WorkflowLinks`.

Set `AppSettings::owner` when a sign-in is in front of the app: a conversation and a run then belong to the caller that started them.
Without it, each caller with the key of the function can read and answer each run whose id it knows.

The example `functions_app` has an agent, an orchestration and a workflow that asks a person.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `azurefunctions`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#azure-functions) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
