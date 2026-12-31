# Agent Framework for Rust

Build AI agents in Rust with the behavior of
[Microsoft Agent Framework](https://github.com/microsoft/agent-framework).

> [!WARNING]
> Version 0.1 is the first release. The interface can change with each 0.x version.
> The tests use prepared answers and never call a real model. Some parts have not met the real service yet:
> [the list](docs/development.md#never-proven-for-real) says which.
> The code compiles for Windows, but the tests have not run there yet.

This is an independent project. Microsoft did not make, review or endorse it.

## Get started

```toml
[dependencies]
agent-framework-rust = { version = "0.1", features = ["openai"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

```rust
let agent = ChatAgent::builder(OpenAiChatClient::from_environment()?)
    .instructions("You are a friendly assistant. Keep your answers brief.")
    .build()?;
let answer = agent.run("What is the largest city in France?").await?;
println!("{}", answer.text());
```

[docs/getting-started.md](docs/getting-started.md) has the complete program, and 17 short [examples](examples/src/bin) in the order in
which a new user reads them.

## Goals

- **Same behavior.** Microsoft's own tests for Python and .NET are the measure. About 14,700 of the 17,300 tests for Python have a Rust
  test with the same name, and each other one has a written reason. Each of the 11,000 tests for .NET has a Rust test, says the same as
  a test for Python, or has a written reason why it does not apply. [parity](parity/README.md) shows the state.
- **Live answers.** Text, tool calls and results arrive while they happen, through every layer.
- **Safe approvals.** An approval counts once, and only for the exact call that the session recorded.
- **Small parts.** One package with a [feature for each part](crates/agent-framework-rust/README.md#features): take only what you need.
  Bring your own transport, storage and tools.

## Compared with

| Project | Version |
| --- | --- |
| Microsoft Agent Framework for Python | 1.29.0 (the reference) |
| Microsoft Agent Framework for .NET | 1.29.0 |
| Microsoft.Extensions.AI | 11.1.0 |

## Development

See [docs/development.md](docs/development.md) and [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[Apache-2.0](LICENSE). [NOTICE](NOTICE) names the projects that this work is based on.
