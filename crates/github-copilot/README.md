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

## Crates of others

Types of these crates are in the interface. Use them from here, then your program needs no second version. A new major version of one of
them comes only with a new version of this package that can break your code.

- `copilot-sdk` 2: `agent_framework_github_copilot::copilot_sdk`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `github-copilot`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#github-copilot-agent) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
