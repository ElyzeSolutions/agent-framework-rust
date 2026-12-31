# agent-framework-rust-types

The data of the framework: messages, contents, answers, streamed updates, usage and errors. The JSON form is the one of Microsoft Agent
Framework for Python, so both can read what the other one saved.

```rust
use agent_framework_types::{Content, Error, Message, Role};

fn main() -> Result<(), Error> {
    let picture = Content::uri("https://example.com/cat.png", Some("image/png"))?;
    let question = Message::new(Role::USER, vec![Content::text("What is this?"), picture]);
    assert_eq!(question.text(), "What is this?");
    Ok(())
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust), which always has this part inside.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#contents-and-messages) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
