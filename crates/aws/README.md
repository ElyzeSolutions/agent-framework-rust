# agent-framework-rust-aws

Signed requests and event streams of Amazon Web Services. The crates for Amazon Bedrock and Anthropic use it.
A program needs it only for a client of its own.

```rust,no_run
use agent_framework_aws::{Credentials, credentials_from, CredentialSource};

/// Keys from a place of the program.
fn keys() -> impl CredentialSource {
    credentials_from(|| async { Ok(Credentials::new("the id of the key", "the secret key")) })
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust).

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#amazon-bedrock) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
