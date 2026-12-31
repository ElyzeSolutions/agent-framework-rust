# agent-framework-rust-program

Child processes for the agents that run in another program: no shell, only the variables that the program needs, and a stop ends the whole
group. The crates for Claude Code and GitHub Copilot use it.

```rust,no_run
use agent_framework_core::types::Result;
use agent_framework_program::{ChildLauncher, Launcher, ProgramCommand, variables};

async fn version() -> Result<Option<i32>> {
    let mut command = ProgramCommand::new("/usr/bin/git");
    command.arguments = vec!["--version".to_owned()];
    command.environment = variables(|_| false);
    let mut program = ChildLauncher::default().launch(command).await?;
    Ok(program.running.wait().await)
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust).

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
