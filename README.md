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

## Speed

The time and the memory that the framework needs, without the model: a server on the same machine answers at once.

| Work | Processor time, Python | Processor time, Rust | Most memory, Python | Most memory, Rust |
| --- | ---: | ---: | ---: | ---: |
| One question, streamed | 3.66 ms | 0.28 ms | 81 MB | 15 MB |
| Ten tool calls, one after the other | 52 ms | 1.64 ms | 86 MB | 16 MB |
| A streamed answer of 5,000 updates | 402 ms | 38 ms | 154 MB | 50 MB |
| An approval, with a restart before the decision | 6.76 ms | 0.46 ms | 81 MB | 16 MB |
| One question after 2,000 messages | 479 ms | 3.56 ms | 104 MB | 48 MB |
| The same, with a sliding window | 50 ms | 5.28 ms | 106 MB | 55 MB |
| The same, with a limit of tokens (`context_window`) | 4,249 ms | 12 ms | 96 MB | 59 MB |
| One of 200 conversations at once, with one tool call | 7.51 ms | 0.54 ms | 159 MB | 83 MB |

The first text of a streamed answer comes after 1.54 ms with Python and 0.12 ms with Rust. A new process gives its first answer
after 362 ms and 4.12 ms. On one thread, 131 and 1,809 of the runs in the last line end in a second.

Python was better in none of these measurements. With a real model you see less of this in one conversation: most of the time of a run
is the time of the model, and that is the same for both. The difference counts with long conversations and with many at once.

Measured on 31 December 2026 on an Apple M4 with macOS 27.2.1: Agent Framework 1.29.0 with Python 3.13.12, and this framework as a
release build with Rust 1.100.0. Other programs ran on the machine, so each line was measured nine times, in turns, and the lowest
processor time counts. This command makes the table, with three times for each line:

```bash
cargo run --release -p versus-rust -- speed python
```

[Time and memory](versus/README.md#time-and-memory) says what each value means.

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
