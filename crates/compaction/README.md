# agent-framework-rust-compaction

Makes long conversations smaller: groups, strategies, summaries and token budgets. Nothing is deleted, and a call is never cut from its
result.

```rust,no_run
use agent_framework_compaction::{Phase, SlidingWindowStrategy, apply_compaction};
use agent_framework_core::types::Result;

/// The model sees the last 20 groups. `ChatAgent::builder(client).compaction(strategy()?)`
fn strategy() -> Result<SlidingWindowStrategy> {
    SlidingWindowStrategy::new(20)
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `compaction`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
