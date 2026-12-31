# agent-framework-rust-purview

Policies of Microsoft Purview as middleware: a forbidden prompt does not reach the model, and a forbidden answer does not reach the reader.

```rust,no_run
use agent_framework_core::types::Result;
use agent_framework_purview::{
    PurviewClient, PurviewPolicyMiddleware, PurviewProcessor, PurviewSettings,
};
use agent_framework_transport::TokenCredential;

fn policy(credential: impl TokenCredential + 'static) -> Result<PurviewPolicyMiddleware> {
    let settings = PurviewSettings::new("My application");
    let client = PurviewClient::new(credential, &settings)?;
    Ok(PurviewProcessor::new(client, settings).agent_middleware())
}
```

## Features

- `reqwest`: the ready way to send requests. On by default.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `purview`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#purview) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
