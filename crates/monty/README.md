# agent-framework-rust-monty

Python code of a model in Monty, an interpreter for a part of Python without access to the computer: the tool `execute_code` with rules and
limits. The program brings the interpreter as a `MontyRuntime`, or the feature `pool` does. Without one, the code does not run.

```rust,no_run
use std::sync::Arc;

use agent_framework_monty::{MontyCodeActProvider, MontyError, MontyOptions, MontyRuntime};

/// `ChatAgent::builder(client).provider(code(runtime)?)`
fn code(runtime: Arc<dyn MontyRuntime>) -> Result<MontyCodeActProvider, MontyError> {
    MontyCodeActProvider::new(runtime, MontyOptions::default())
}
```

## Features

- `pool`: runs the interpreter in processes of its own. `cargo install monty-runtime` puts the program on a computer.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `monty`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#code-in-monty) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
