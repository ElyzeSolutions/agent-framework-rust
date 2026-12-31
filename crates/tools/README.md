# agent-framework-rust-tools

Tools that run something on the computer of the agent: a local shell, a shell in a container, and Python code that calls the other tools. A
person approves each call, unless the program says otherwise.

```rust,no_run
use agent_framework_tools::shell::{LocalShellOptions, LocalShellTool, ShellError};

fn shell() -> Result<LocalShellTool, ShellError> {
    LocalShellTool::new(LocalShellOptions::default())
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `tools`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#local-shell-and-shell-in-a-container) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
