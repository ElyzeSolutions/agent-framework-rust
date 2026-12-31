# agent-framework-rust-durable

Durable agents and workflows on the Durable Task Scheduler: a run continues after a restart of the program.

```rust,no_run
use std::sync::Arc;

use agent_framework_core::Agent;
use agent_framework_core::types::Result;
use agent_framework_durable::{DurableAgent, Tasks};

/// The work of a program. `Worker` runs it with the scheduler, and `MemoryHub` runs it in a test.
fn tasks(agent: Arc<dyn Agent>) -> Result<Tasks> {
    let mut tasks = Tasks::new();
    DurableAgent::new(agent)?.register(&mut tasks)?;
    Ok(tasks)
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `durable`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#durable-agents) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
