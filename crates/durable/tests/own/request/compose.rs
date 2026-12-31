//! What a caller gives to an agent, as a request.

use std::sync::Arc;

use agent_framework_core::types::{Content, FunctionCall, JsonMap, Message, Result, Role};
use agent_framework_core::{
    AgentExt, BoxFuture, ChatOptions, MessageSource, MiddlewareSet, RunLimits, ToolCall, from_fn,
};
use agent_framework_durable::{DurableClient, DurableRunRequest, MemoryHub};
use agent_framework_testkit::{in_time, tool};
use serde_json::{Value, json};

fn compose(input: &[Message]) -> DurableRunRequest {
    DurableRunRequest::compose(input, ChatOptions::default(), "c1").unwrap()
}

fn extra(values: &Value) -> ChatOptions {
    let extra: JsonMap = values.as_object().unwrap().clone();
    ChatOptions {
        extra,
        ..ChatOptions::default()
    }
}

#[test]
fn texts_of_a_person_are_one_text() {
    let request = compose(&[Message::user("one"), Message::user("two")]);
    assert_eq!(request.message, "one\ntwo");
    assert_eq!(request.context_messages, None);
}

/// One of them is enough, and then all messages go as they are.
#[test]
fn a_message_that_is_more_than_text_goes_whole() {
    let call = FunctionCall::new("call", "send", "{}");
    let others = [
        Message::new(
            Role::USER,
            vec![
                Content::text("look"),
                Content::uri("https://example.com/a.png", Some("image/png")).unwrap(),
            ],
        ),
        Message::new(
            Role::USER,
            vec![Content::approval_response(
                "question",
                true,
                Some(call.into()),
            )],
        ),
        Message::new(Role::ASSISTANT, vec![Content::text("before")]),
        Message::new(Role::USER, Vec::new()),
    ];
    for other in others {
        let input = [Message::user("text"), other];
        let sent = compose(&input).to_json().unwrap();
        let read = DurableRunRequest::from_json(sent).unwrap();
        let messages = read.context_messages.unwrap().into_iter();
        let messages: Vec<Message> = messages
            .map(|message| serde_json::from_value(Value::Object(message)).unwrap())
            .collect();
        assert_eq!(json!(messages), json!(input));
    }
}

#[test]
fn two_options_are_for_the_agent_and_not_for_its_model() {
    let options =
        extra(&json!({"enable_tool_calls": false, "wait_for_response": false, "speed": "fast"}));
    let request = DurableRunRequest::compose(&[Message::user("x")], options, "c1").unwrap();
    assert!(!request.enable_tool_calls);
    assert!(!request.wait_for_response);
    assert_eq!(json!(request.options), json!({"speed": "fast"}));

    let request = compose(&[Message::user("x")]);
    assert!(request.enable_tool_calls);
    assert!(request.wait_for_response);

    for name in ["enable_tool_calls", "wait_for_response"] {
        let options = extra(&json!({name: "private"}));
        let error = DurableRunRequest::compose(&[Message::user("x")], options, "c1").unwrap_err();
        let error = error.to_string();
        assert!(error.contains(name), "{error}");
        assert!(!error.contains("private"), "{error}");
    }
}

/// Nobody writes to it.
struct NoMessages;

impl MessageSource for NoMessages {
    fn receive(&self) -> BoxFuture<'_, Result<Vec<(String, Message)>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn acknowledge<'a>(&'a self, _: &'a [String]) -> BoxFuture<'a, Result<()>> {
        Box::pin(async { Ok(()) })
    }

    fn close(&self) -> BoxFuture<'_, Result<bool>> {
        Box::pin(async { Ok(true) })
    }
}

/// A limit that nobody follows is worse than an error, so nothing is sent.
#[tokio::test(start_paused = true)]
async fn code_of_the_caller_is_refused() {
    let agent = DurableClient::new(MemoryHub::new()).agent("agent").unwrap();
    let pass =
        from_fn(|context: &mut ToolCall, next| Box::pin(async move { next.run(context).await }));
    let refused = [
        (agent.run("x").limits(RunLimits::default()), "A limit"),
        (
            agent.run("x").late_messages(Arc::new(NoMessages)),
            "late messages",
        ),
        (
            agent.run("x").tool(tool("send", &[], |_| String::new())),
            "A tool",
        ),
        (
            agent
                .run("x")
                .middleware(MiddlewareSet::default().with_tool(pass)),
            "Middleware",
        ),
    ];
    for (run, part) in refused {
        let error = in_time(run).await.unwrap_err().to_string();
        assert!(error.contains(part), "{error}");
    }
}
