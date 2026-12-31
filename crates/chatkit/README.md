# agent-framework-rust-chatkit

Agents behind the chat window of OpenAI ChatKit: the JSON of threads, items and events, and the conversions from and to messages.

```rust,no_run
use agent_framework_chatkit::types::ThreadItem;
use agent_framework_chatkit::{ThreadItemConverter, stream_agent_response};
use agent_framework_core::types::Result;
use agent_framework_core::{Agent, RunRequest};
use futures_util::StreamExt as _;

/// `items` are the last items of a thread that belongs to the person.
async fn answer(agent: &dyn Agent, thread_id: &str, items: &[ThreadItem]) -> Result<()> {
    let messages = ThreadItemConverter::new().to_agent_input(items).await?;
    let answer = agent.respond(RunRequest::new(messages));
    let mut events = std::pin::pin!(stream_agent_response(answer, thread_id, None));
    while let Some(event) = events.next().await {
        if let Some(event) = event?.for_browser() {
            println!("data: {}\n", serde_json::to_string(&event)?);
        }
    }
    Ok(())
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `chatkit`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#chatkit) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
