# agent-framework-rust-typesafe

The client of [TypeSafe AI](https://typesafe.ai): questions with a number, a label or a score as their answer.

```rust,no_run
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest, Delivery};
use agent_framework_typesafe::{Question, Questions, SystemOneResponse, TypeSafeChatClient};

async fn is_urgent(text: &str) -> Result<()> {
    // The key comes from `TYPESAFE_API_KEY`.
    let client = TypeSafeChatClient::from_environment()?;
    let questions = Questions::new().with("urgent", Question::noul("Is this urgent?"));
    let options = ChatOptions { response_format: Some(questions.into()), ..ChatOptions::default() };
    let request = ChatRequest::new(vec![Message::user(text)], options);
    let answer = client.respond(request.with_delivery(Delivery::Whole)).finish().await?;
    let answers = answer.raw.get::<SystemOneResponse>();
    println!("{:?}", answers.and_then(|answers| answers.noul("urgent")));
    Ok(())
}
```

## Features

- `reqwest`: the ready way to send requests. On by default.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `typesafe`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#typesafe-client) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
