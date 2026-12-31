# agent-framework-rust-orchestrations

Teams of agents as ready workflows: sequential, concurrent, group chat, handoff and Magentic.

```rust,no_run
use std::sync::Arc;

use agent_framework_core::Agent;
use agent_framework_core::types::{AgentResponse, Result};
use agent_framework_orchestrations::SequentialBuilder;

async fn slogan(writer: Arc<dyn Agent>, reviewer: Arc<dyn Agent>) -> Result<()> {
    let workflow = SequentialBuilder::new([&writer, &reviewer]).build()?;
    let result = workflow.run("Write a slogan for a bicycle.".to_owned()).await?;
    for answer in result.outputs::<AgentResponse>() {
        println!("{}", answer.text());
    }
    Ok(())
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `orchestrations`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#orchestrations) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
