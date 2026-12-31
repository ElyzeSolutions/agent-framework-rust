# agent-framework-rust-github-copilot

The GitHub Copilot program on this computer as an agent, with the tools and the approvals of the framework.

```rust,no_run
use agent_framework_core::types::Result;
use agent_framework_core::{AgentExt, Session};
use agent_framework_github_copilot::GitHubCopilotAgent;

async fn ask() -> Result<String> {
    let agent = GitHubCopilotAgent::builder()
        .instructions("You are a helpful assistant.")
        .build()?;
    let session = Session::new();
    let answer = agent.run("What is in this folder?").session(&session).await?;
    Ok(answer.text())
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `github-copilot`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#github-copilot-agent) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
