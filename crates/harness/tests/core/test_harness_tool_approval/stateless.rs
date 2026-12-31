//! Without a session of the caller, no answer can run a tool.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, Message, Result};
use agent_framework_core::{BoxFuture, ContextProvider, Session, Turn};
use serde_json::json;

use crate::talk::{Talk, call, empty_call, guarded, guarded_echo, message_kinds, user, yes};

/// A provider that adds nothing. It remembers the sessions.
#[derive(Default)]
struct Context(Arc<Mutex<Vec<Session>>>);

impl ContextProvider for Context {
    fn id(&self) -> &'static str {
        "context"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        self.0.lock().unwrap().push(turn.session.clone());
        Box::pin(std::future::ready(Ok(())))
    }
}

#[tokio::test]
async fn test_sessionless_approval_resume_with_context_provider_is_not_authoritative() {
    let approved = guarded("approved_tool", "approved");
    let talk = Talk::build(|agent| agent.tools(approved.clone()).provider(Context::default()));
    talk.calls([empty_call("approved-call", "approved_tool")])
        .says("done");
    let first = talk
        .run_with("request approval", |request| request.session = None)
        .await;
    let mut messages = vec![Message::user("request approval")];
    messages.extend(first.response().messages.clone());
    messages.push(user(vec![yes(&first.requests()[0])]));
    let resumed = talk
        .run_with(messages, |request| request.session = None)
        .await;
    assert_eq!(approved.call_count(), 0);
    assert_eq!(message_kinds(&resumed), [["text"]]);
}

#[tokio::test]
async fn test_framework_created_session_becomes_authoritative_when_reused_by_caller() {
    let approved = guarded_echo("approved_tool");
    let provider = Context::default();
    let sessions = Arc::clone(&provider.0);
    let talk = Talk::build(|agent| agent.tools(approved.clone()).provider(provider));
    talk.calls([call(
        "approved-call",
        "approved_tool",
        json!({"value": "1"}),
    )])
    .says("done");
    let first = talk
        .run_with("request approval", |request| request.session = None)
        .await;
    assert_eq!(approved.call_count(), 0);
    let session = sessions.lock().unwrap()[0].clone();
    assert!(!session.contains("tool_approval"));
    let request = &first.requests()[0];
    let mut changed = (*request.as_approval_request().unwrap().function_call).clone();
    changed.as_function_call_mut().unwrap().arguments = Some(r#"{"value": "999"}"#.into());
    let id = &request.as_approval_request().unwrap().id;
    let answer = Content::approval_response(id, true, Some(changed));
    let mut messages = vec![Message::user("request approval")];
    messages.extend(first.response().messages.clone());
    messages.push(user(vec![answer]));
    let _ = talk
        .run_with(messages, |request| request.session = Some(session.clone()))
        .await
        .response();
    assert_eq!(approved.call_count(), 0);
    let sessions = sessions.lock().unwrap();
    assert_eq!(sessions[1], sessions[0]);
}
