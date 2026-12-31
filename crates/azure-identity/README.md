# agent-framework-rust-azure-identity

Sign in to Azure: with the Azure CLI on your computer, and with a managed identity, a workload identity or an app in Azure. Behind it is
[`azure_identity`](https://crates.io/crates/azure_identity), the official library of Microsoft. This crate adds a chain, the usual variables,
the choice of a tenant and a store that renews a token before its end.

```rust,no_run
use agent_framework_azure_identity::AzureCredential;
use agent_framework_transport::TokenCredential;

async fn token() -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    // The first way to sign in that works here.
    let credential = AzureCredential::default_chain()?;
    credential.token("https://cognitiveservices.azure.com/.default").await
}
```

Give the credential to a client, for example with `OpenAiChatClient::builder().credential(credential)`.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `azure-identity`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
