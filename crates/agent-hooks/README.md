# agent-framework-rust-agent-hooks

The agent hooks contract ([AGENT-HOOKS-0.1](https://github.com/responsibleai/agent-hooks)) as middleware: a hook sees what an agent does at
eight points, and can refuse or change it.

```rust,no_run
use agent_framework_agent_hooks::AgentHooks;
use agent_framework_agent_hooks::sdk::{AgentContext, Interceptor, Verdict};
use agent_framework_core::MiddlewareSet;
use agent_framework_core::types::Result;

struct NoSecrets;

#[async_trait::async_trait]
impl Interceptor for NoSecrets {
    async fn intercept(&self, context: &AgentContext) -> Verdict {
        let target = context.get("target").map(ToString::to_string);
        if target.is_some_and(|target| target.contains("secret")) {
            return Verdict::deny(Some("egress_blocked".to_owned()), None);
        }
        Verdict::allow()
    }
}

/// `ChatAgent::builder(client).middleware(hooks()?)`
fn hooks() -> Result<MiddlewareSet> {
    AgentHooks::new().interceptor(NoSecrets).middleware()
}
```

## Crates of others

Types of these crates are in the interface. Use them from here, then your program needs no second version. A new major version of one of
them comes only with a new version of this package that can break your code.

- `agent-hooks-sdk` 0.1.0-beta.3: `agent_framework_agent_hooks::sdk`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `agent-hooks`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#agent-hooks) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
