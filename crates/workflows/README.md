# agent-framework-rust-workflows

Graph workflows: executors that send typed messages along edges, in rounds that can be saved and continued. An agent can be an executor,
and a workflow can be an agent.

```rust,no_run
use agent_framework_core::types::Result;
use agent_framework_workflows::{Context, Executor, Workflow, WorkflowBuilder};

fn text_workflow() -> Result<Workflow> {
    // `Context<String>`: this executor sends texts to the next one.
    let upper = Executor::function("upper_case", |text: String, context: Context<String>| async move {
        context.send(text.to_uppercase());
        Ok(())
    })?;
    // `Context<(), String>`: this one sends nothing, and its texts are outputs of the workflow.
    let reverse =
        Executor::function("reverse_text", |text: String, context: Context<(), String>| async move {
            context.output(text.chars().rev().collect::<String>());
            Ok(())
        })?;
    // `build` checks the types at each edge.
    WorkflowBuilder::new(&upper).edge(&upper, &reverse).build()
}
```

Files of checkpoints get the default rights of the process. On a machine with several users, the folder must be private.

## Features

- `evaluation`: scores the agents and the output of a workflow.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `workflows`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#workflows) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
