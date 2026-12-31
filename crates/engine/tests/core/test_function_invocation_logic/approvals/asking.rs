//! The model calls a tool that a person must approve first.

use agent_framework_core::types::{Content, Role};
use agent_framework_testkit::{FakeClient, Play, answer, options, say};

use super::super::{call, function_calls};
use super::{asked, call_of, guarded, is_idle, shape, user};

fn asks() -> FakeClient {
    FakeClient::new([answer(vec![call("1", "test_func", "value1")]), say("done")])
}

#[tokio::test]
async fn test_approval_requests_in_assistant_message() {
    let (tool, calls) = guarded("test_func");
    let end = Play::new(&asks(), options(&[tool])).whole().await.unwrap();
    let messages = &end.response.messages;
    assert_eq!(messages[0].role, Role::ASSISTANT);
    assert_eq!(
        shape(messages),
        [["function_call", "function_approval_request"]]
    );
    assert!(is_idle(&calls));
}

#[tokio::test]
async fn test_no_duplicate_function_calls_after_approval_processing() {
    let (tool, _) = guarded("test_func");
    let client = asks();
    let options = options(&[tool]);
    let first = Play::new(&client, options.clone()).whole().await.unwrap();
    let mut messages = first.response.messages;
    let request = asked(&messages).remove(0);
    let inner = call_of(&request).clone();
    let answer = Content::approval_response(super::id_of(&request), true, Some(inner.into()));
    messages.push(user(vec![answer]));
    let before = messages.clone();
    Play::new(&client, options)
        .messages(messages.clone())
        .whole()
        .await
        .unwrap();
    assert_eq!(messages, before);
    assert_eq!(function_calls(&messages).len(), 1);
    let requests = client.requests();
    assert!(function_calls(requests[1].messages.visible()).len() <= 1);
}

#[tokio::test]
async fn test_streaming_approval_request_generated() {
    let (tool, calls) = guarded("test_func");
    let played = Play::new(&asks(), options(&[tool])).stream().await;
    let requests: Vec<_> = played
        .contents()
        .filter_map(Content::as_approval_request)
        .collect();
    assert_eq!(requests.len(), 1);
    let asked = requests[0].function_call.as_function_call().unwrap();
    assert_eq!(asked.name, "test_func");
    assert!(is_idle(&calls));
}

#[tokio::test]
async fn test_streaming_approval_requests_in_assistant_message() {
    let (tool, calls) = guarded("test_func");
    let played = Play::new(&asks(), options(&[tool])).stream().await;
    assert_eq!(
        played.kinds(),
        ["function_call", "function_approval_request"]
    );
    let roles: Vec<_> = played
        .updates
        .iter()
        .filter_map(|update| update.role.clone())
        .collect();
    assert!(roles.iter().all(|role| *role == Role::ASSISTANT));
    assert!(is_idle(&calls));
}
