//! The provider takes its answer back. Then nothing of that answer happened.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap};
use agent_framework_core::{MiddlewareSet, Session, ToolCall, ToolMode, from_fn, keys};
use agent_framework_testkit::{FakeClient, Play, Reply, answer, options, tool, update};
use serde_json::{Value, json};

use super::empty_call;

/// Finds the error of the provider again, also after the loop added a detail to it.
#[derive(Debug)]
struct Mark(u32);

impl std::fmt::Display for Mark {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "mark {}", self.0)
    }
}

impl std::error::Error for Mark {}

fn invalidated() -> Error {
    let text = "provider invalidated partial response output";
    Error::new(ErrorKind::ResponseInvalidated, text).with_source(Mark(7))
}

fn assert_same(error: &Error) {
    assert_eq!(error.kind(), ErrorKind::ResponseInvalidated);
    assert_eq!(error.downcast_ref::<Mark>().unwrap().0, 7);
}

/// The service gives these parts and takes them back. A reader of a whole answer sees none.
fn broken(contents: Vec<Content>, is_streamed: bool) -> Reply {
    let updates = if is_streamed {
        vec![update(contents)]
    } else {
        Vec::new()
    };
    Reply::Broken(updates, invalidated())
}

#[tokio::test]
async fn test_response_invalidation_short_circuits_current_iteration() {
    for is_streamed in [false, true] {
        let middleware_calls = Arc::new(AtomicU32::new(0));
        let counter = Arc::clone(&middleware_calls);
        let middleware =
            MiddlewareSet::new().with_tool(from_fn(move |call: &mut ToolCall, next| {
                let counter = Arc::clone(&counter);
                Box::pin(async move {
                    counter.fetch_add(1, Ordering::SeqCst);
                    next.run(call).await
                })
            }));
        let guarded = tool("guarded", &["value"], |_| String::new()).needs_approval();
        let session = Session::new();
        session.set_service_id(Some(json!("existing-session")));
        session.set(
            keys::BUDGET,
            json!({"attempt_count": 0, "total_function_calls": 2}),
        );
        let arguments = JsonMap::from_iter([("value".to_owned(), json!("x"))]);
        let call = Content::function_call("invalid-call", "guarded", arguments);
        let client = FakeClient::new([broken(vec![call], is_streamed)]);
        let play = Play::new(&client, options(std::slice::from_ref(&guarded)));
        let play = play.session(&session).middleware(middleware);
        let played = play.run(is_streamed).await;
        assert_same(played.end.as_ref().unwrap_err());
        assert_eq!(client.calls(), 1);
        assert_eq!(middleware_calls.load(Ordering::SeqCst), 0);
        assert_eq!(guarded.call_count(), 0);
        assert!(!session.contains(keys::BUDGET));
        assert_eq!(session.service_id(), Some(json!("existing-session")));
        let expected: &[&str] = if is_streamed { &["function_call"] } else { &[] };
        assert_eq!(played.kinds(), expected);
    }
}

#[tokio::test]
async fn test_response_invalidation_restores_structured_continuation_snapshot() {
    for is_streamed in [false, true] {
        let valid = json!({"conversation_id": "valid", "metadata": {"generation": 1}});
        let session = Session::new();
        session.set_service_id(Some(valid.clone()));
        let own = session.clone();
        let client = FakeClient::new([Reply::decide(move |_| {
            let wrong = json!({"conversation_id": "invalid", "metadata": {"generation": 2}});
            own.set_service_id(Some(wrong));
            invalidated()
        })]);
        let play = Play::new(&client, options(&[]));
        let play = play.session(&session);
        let played = play.run(is_streamed).await;
        assert_same(played.end.as_ref().unwrap_err());
        assert_eq!(session.service_id(), Some(valid));
    }
}

#[tokio::test]
async fn test_invalidated_final_no_tool_response_preserves_prior_continuation() {
    for is_streamed in [false, true] {
        let local = tool("local_tool", &[], |_| "result".to_owned());
        let session = Session::new();
        session.set_service_id(Some(json!("starting-continuation")));
        session.set(keys::BUDGET, json!({"attempt_count": 0}));
        let mut first = answer(vec![empty_call("valid-call", "local_tool")]);
        first.conversation_id = Some("valid-continuation".to_owned());
        let mut wrong = update(vec![empty_call("invalid-call", "local_tool")]);
        wrong.conversation_id = Some("invalid-continuation".to_owned());
        let updates = if is_streamed { vec![wrong] } else { Vec::new() };
        let last = Reply::Broken(updates, invalidated());
        let client = FakeClient::new([first]).with_final(last);
        let play = Play::new(&client, options(std::slice::from_ref(&local)));
        let play = play.config(|config| config.limits.model_calls = 1);
        let play = play.session(&session);
        let played = play.run(is_streamed).await;
        assert_same(played.end.as_ref().unwrap_err());
        let requests = client.requests();
        assert_eq!(requests.len(), 2);
        let choice = requests[1].options.tool_choice.as_ref().unwrap();
        assert_eq!(choice.mode(), ToolMode::None);
        assert_eq!(local.call_count(), 1);
        assert_eq!(session.get::<Value>(keys::BUDGET).unwrap(), None);
        assert_eq!(session.service_id(), Some(json!("valid-continuation")));
    }
}
