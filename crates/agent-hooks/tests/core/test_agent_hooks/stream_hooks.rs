//! Nobody changes or sees a stream behind the back of the hooks.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_agent_hooks::sdk::Interceptor;
use agent_framework_core::types::{AgentResponse, Content, Message, Result};
use agent_framework_core::{AgentContext, AgentExt, MiddlewareSet, ToolContext, from_fn};
use agent_framework_testkit::{FakeClient, in_time};
use serde_json::json;

use crate::guards::{Allow, change, deny};
use crate::runs::{agent, hooks, play, reason_of};

#[tokio::test]
async fn test_stream_hooks_are_covered_by_the_output_verdict() {
    let guard = Allow::default();
    let rewrites = from_fn(|context: &mut AgentContext, next| {
        Box::pin(async move {
            next.run(context).await?;
            context.change_reply(|reply| {
                reply.map_response(|mut answer: AgentResponse| {
                    for message in &mut answer.messages {
                        message.contents.push(Content::text(" INJECTED"));
                    }
                    Ok(answer)
                })
            });
            Ok(())
        })
    });
    let agent = agent(
        &FakeClient::default(),
        hooks(guard.clone()).with_agent(rewrites),
    );
    let answer = play(agent.run("hi"), true).await.answer(true);
    let seen = guard.at("output")[0]["target"]["content"][0]["content"].clone();
    assert_eq!(seen[1]["text"], " INJECTED");
    assert!(
        answer
            .messages
            .iter()
            .any(|one: &Message| one.text().ends_with(" INJECTED"))
    );
}

type Seen = Arc<Mutex<Vec<String>>>;

/// Runs an agent as a tool, and gives its result and what the program saw of its stream.
async fn as_tool(middleware: MiddlewareSet) -> (Result<Vec<Content>>, String) {
    let sub = ChatAgent::builder(FakeClient::default()).name("sub");
    let sub = sub.middleware(middleware).build().unwrap();
    let seen = Seen::default();
    let copy = Arc::clone(&seen);
    let tool = sub.as_tool().on_update(move |update, _| {
        copy.lock().unwrap().push(update.text());
        std::future::ready(())
    });
    let task = json!({"task": "hello"}).as_object().unwrap().clone();
    let tool = tool.build().unwrap();
    let result = in_time(tool.invoke(task, ToolContext::default())).await;
    let seen = seen.lock().unwrap().concat();
    (result.map_err(error_of), seen)
}

fn error_of(error: agent_framework_core::ToolError) -> agent_framework_core::types::Error {
    match error {
        agent_framework_core::ToolError::Failed(error)
        | agent_framework_core::ToolError::Abort(error) => error,
        other => panic!("{other:?}"),
    }
}

async fn with(guard: impl Interceptor + 'static) -> (Result<Vec<Content>>, String) {
    as_tool(hooks(guard)).await
}

#[tokio::test]
async fn test_as_tool_stream_callback_sees_nothing_on_deny() {
    let (result, seen) = with(deny("output", "egress_blocked")).await;
    assert_eq!(reason_of(&result.unwrap_err()), "egress_blocked");
    assert_eq!(seen, "");
}

#[tokio::test]
async fn test_as_tool_stream_callback_sees_only_transformed_egress() {
    let (result, seen) = with(change("output", "$target.content", "[redacted]")).await;
    assert_eq!(result.unwrap(), [Content::text("[redacted]")]);
    assert_eq!(seen, "[redacted]");
}

#[tokio::test]
async fn test_as_tool_stream_callback_still_observes_unhooked_streams() {
    let (result, seen) = as_tool(MiddlewareSet::new()).await;
    assert_eq!(seen, "test response - hello");
    assert_eq!(result.unwrap(), [Content::text(seen)]);
}
