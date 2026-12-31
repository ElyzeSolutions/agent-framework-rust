//! A listener gets a copy without the objects of the provider.

use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ApprovalRequest, CodeInterpreterResult, Content,
    ContentKind, FunctionCall, FunctionResult, McpResult, Message, Raw, Result, Role, ToolOutput,
};
use agent_framework_durable::{TurnInfo, TurnListener};
use agent_framework_testkit::{FakeClient, say, tool};
use serde_json::json;

use crate::host::{Host, Plain, chat};
use crate::service::{builder, durable};
use crate::test_invocation_safety::call_lookup;

/// What only the provider may see.
struct Secret;

/// Keeps what it hears.
#[derive(Clone, Default)]
struct Heard {
    updates: Arc<Mutex<Vec<AgentResponseUpdate>>>,
    answers: Arc<Mutex<Vec<AgentResponse>>>,
}

impl TurnListener for Heard {
    fn update<'a>(
        &'a self,
        update: &'a AgentResponseUpdate,
        _: &'a TurnInfo,
    ) -> BoxFuture<'a, Result<()>> {
        self.updates.lock().unwrap().push(update.clone());
        Box::pin(std::future::ready(Ok(())))
    }

    fn answer<'a>(
        &'a self,
        answer: &'a AgentResponse,
        _: &'a TurnInfo,
    ) -> BoxFuture<'a, Result<()>> {
        self.answers.lock().unwrap().push(answer.clone());
        Box::pin(std::future::ready(Ok(())))
    }
}

fn secret(content: impl Into<Content>) -> Content {
    let mut content = content.into();
    content.raw = Raw::new(Secret);
    content
}

/// A secret content inside of each kind that can have one.
fn nested() -> Vec<Content> {
    let leaf = || secret("original answer");
    let call = secret(FunctionCall::new("c", "lookup", "{}"));
    let output = ToolOutput::Content(Box::new(leaf()));
    vec![
        leaf(),
        secret(FunctionResult::new("c", vec![leaf()])),
        secret(CodeInterpreterResult {
            outputs: Some(vec![leaf()]),
            ..CodeInterpreterResult::default()
        }),
        secret(McpResult {
            call_id: "m".to_owned(),
            output: Some(ToolOutput::List(vec![output])),
        }),
        secret(ApprovalRequest {
            id: "a".to_owned(),
            function_call: Box::new(call),
        }),
    ]
}

/// The contents are the same as before, and no object is left at any depth.
fn check_no_secret(contents: &[Content]) {
    assert_eq!(json!(contents), json!(nested()));
    for content in contents {
        assert_eq!(content.raw.len(), 0);
        let inner: Vec<&Content> = match &content.kind {
            ContentKind::FunctionResult(result) => result.items.iter().flatten().collect(),
            ContentKind::CodeInterpreterResult(result) => result.outputs.iter().flatten().collect(),
            ContentKind::McpResult(result) => match &result.output {
                Some(ToolOutput::List(list)) => {
                    let list = list.iter().map(|one| match one {
                        ToolOutput::Content(content) => &**content,
                        _ => panic!("it is a content"),
                    });
                    list.collect()
                }
                _ => panic!("it is a list"),
            },
            ContentKind::ApprovalRequest(request) => vec![&*request.function_call],
            _ => Vec::new(),
        };
        assert!(
            inner
                .iter()
                .all(|content| content.raw.get::<Secret>().is_none())
        );
    }
}

#[tokio::test]
async fn test_callback_omits_raw_at_every_core_depth_but_preserves_public_graph() {
    let mut message = Message::new(Role::ASSISTANT, nested());
    message.raw = Raw::new(Secret);
    let answer = AgentResponse {
        messages: vec![message],
        response_id: Some("response-1".to_owned()),
        raw: Raw::new(Secret),
        ..AgentResponse::default()
    };
    let update = AgentResponseUpdate {
        contents: nested(),
        raw: Raw::new(Secret),
        ..AgentResponseUpdate::default()
    };
    let agent = Plain::new([Ok(answer)]).streaming(vec![update]);
    let heard = Heard::default();
    let mut host = Host::new(agent.durable().with_listener(Arc::new(heard.clone())));
    host.say("question", "turn").await;
    let updates = heard.updates.lock().unwrap();
    assert_eq!((updates.len(), updates[0].raw.len()), (1, 0));
    check_no_secret(&updates[0].contents);
    let answers = heard.answers.lock().unwrap();
    assert_eq!((answers.len(), answers[0].raw.len()), (1, 0));
    assert_eq!(answers[0].response_id.as_deref(), Some("response-1"));
    assert_eq!(answers[0].messages[0].raw.len(), 0);
    check_no_secret(&answers[0].messages[0].contents);
}

/// A listener gets a reference that nobody can write to, so it only can hold a call for some time.
#[tokio::test]
async fn test_stream_callback_cannot_change_actual_core_tool_arguments_or_delivered_response() {
    let lookup = tool("lookup", &["key"], |values| {
        format!("value:{}", values["key"])
    });
    let client = FakeClient::new([call_lookup(None), say("original answer")]);
    let heard = Heard::default();
    let agent = durable(builder(&client).tools(vec![lookup.clone()]));
    let mut host = Host::new(agent.with_listener(Arc::new(heard.clone())));
    let answer = host.say("Use lookup", "raw-isolation").await;
    assert_eq!(answer.text(), "original answer");
    assert_eq!((lookup.call_count(), client.calls()), (1, 2));
    assert_eq!(heard.answers.lock().unwrap()[0].text(), "original answer");
    assert_eq!(host.result_text("raw-isolation"), "original answer");
}

#[tokio::test]
async fn test_missing_callback_or_context_does_not_attempt_a_snapshot() {
    let client = FakeClient::new([say("answer")]);
    let mut host = Host::new(chat(&client));
    assert_eq!(host.say("question", "turn").await.text(), "answer");
}
