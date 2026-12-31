# agent-framework-rust-evaluation

Evaluations: checks of the answers of agents in the program, a trait for services that score, and gates for a build.

```rust,no_run
use agent_framework_core::Agent;
use agent_framework_core::types::Result;
use agent_framework_evaluation::{AgentEvaluation, Case, keyword_check};

async fn knows_paris(agent: impl Agent + 'static) -> Result<bool> {
    let results = AgentEvaluation::new(["What is the capital of France?"])
        .agent(&agent)
        .check(keyword_check(["Paris"], Case::Ignore))
        .run()
        .await?;
    Ok(results.iter().all(|result| result.all_passed()))
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `evaluation`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
