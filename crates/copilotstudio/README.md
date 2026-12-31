# agent-framework-rust-copilotstudio

An agent of Microsoft Copilot Studio as an agent of the framework.

```rust,no_run
use agent_framework_copilotstudio::CopilotStudioAgent;
use agent_framework_core::types::Result;
use agent_framework_core::{AgentExt, Session};

async fn ask(token: &str) -> Result<String> {
    let agent = CopilotStudioAgent::builder()
        .environment_id("00000000-0000-0000-0000-000000000000")
        .agent_identifier("contoso_guide")
        .token(token)
        .build()?;
    let session = Session::new();
    let answer = agent.run("What is the capital of France?").session(&session).await?;
    Ok(answer.text())
}
```

## Features

- `reqwest`: the ready way to send requests. On by default.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `copilotstudio`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#copilot-studio-agent) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
