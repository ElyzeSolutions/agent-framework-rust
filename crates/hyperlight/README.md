# agent-framework-rust-hyperlight

Code of a model in small virtual machines of Hyperlight: the tool `execute_code` with rules and limits for files, network, tools, time and
memory. The program brings the machine as a `SandboxRuntime`, or the feature `wasm` does: [how to build and test
it](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/hyperlight.md). Without a machine, the code does not run.

```rust,no_run
use std::sync::Arc;

use agent_framework_hyperlight::{
    HyperlightCodeActProvider, HyperlightError, HyperlightOptions, SandboxRuntime, Sandboxes,
};

/// `ChatAgent::builder(client).provider(code(runtime)?)`
fn code(runtime: Arc<dyn SandboxRuntime>) -> Result<HyperlightCodeActProvider, HyperlightError> {
    HyperlightCodeActProvider::new(Sandboxes::new(runtime), HyperlightOptions::default())
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `hyperlight`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#code-in-hyperlight) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
