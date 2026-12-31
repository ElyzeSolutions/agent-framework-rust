//! A person says yes or no. A yes runs the call one time, and a no gives an error result to the model.

use agent_framework_core::Session;
use agent_framework_core::types::{Content, Message, Role};
use agent_framework_testkit::{FakeAgent, FakeClient, answer, restored, results, say};
use serde_json::json;

use super::super::call;
use super::{
    DONE, REFUSED, asked, guarded, is_idle, local_call, no, outcome, seen, shape, turn, user, yes,
};

/// The results that can end up in a history. A text says nothing about an approval.
const TEXTS: [&str; 3] = [
    "approved result",
    "before [APPROVAL_PENDING] after",
    "[APPROVAL_PENDING]",
];

#[tokio::test]
async fn test_rejected_approval() {
    let (approved, approved_calls) = guarded("approved_func");
    let (rejected, rejected_calls) = guarded("rejected_func");
    let tools = [approved, rejected];
    let calls = vec![
        call("1", "approved_func", "value1"),
        call("2", "rejected_func", "value2"),
    ];
    let client = FakeClient::new([answer(calls), say(DONE)]);
    let session = Session::new();
    let first = turn(
        &client,
        &tools,
        &session,
        vec![Message::user("hello")],
        false,
    )
    .await;
    let mut messages = first.response().messages.clone();
    let request = "function_approval_request";
    assert_eq!(
        shape(&messages),
        [["function_call", "function_call", request, request]]
    );
    let requests = asked(&messages);
    let decision = user(vec![yes(&requests[0]), no(&requests[1])]);
    messages.push(decision.clone());

    let second = turn(&client, &tools, &session, messages.clone(), false).await;
    let response = second.response();
    let expected = [vec!["function_result", "function_result"], vec!["text"]];
    assert_eq!(shape(&response.messages), expected);
    assert_eq!(
        messages.last(),
        Some(&decision),
        "the input does not change"
    );
    let expected = [("1", "approved_func result"), ("2", REFUSED)];
    assert_eq!(outcome(response), expected);
    assert_eq!(seen(&approved_calls), [json!({"arg1": "value1"})]);
    assert!(is_idle(&rejected_calls));
    assert_eq!(response.messages[0].role, Role::TOOL);
}

#[tokio::test]
async fn test_persisted_approval_messages_replay_correctly() {
    let (tool, calls) = guarded("test_func");
    let tools = [tool];
    let client = FakeClient::new([answer(vec![call("1", "test_func", "value1")]), say(DONE)]);
    let session = Session::new();
    let first = turn(
        &client,
        &tools,
        &session,
        vec![Message::user("hello")],
        false,
    )
    .await;
    let mut messages = vec![Message::user("hello")];
    messages.extend(first.response().messages.clone());
    messages.push(user(vec![yes(&asked(&messages)[0])]));
    let second = turn(&client, &tools, &session, messages, false).await;
    assert_eq!(second.response().messages[1].text(), DONE);
    assert_eq!(seen(&calls).len(), 1);
    let requests = client.requests();
    let sent: Vec<_> = requests[1].messages.visible().cloned().collect();
    assert_eq!(
        shape(&sent),
        [["text"], ["function_call"], ["function_result"]]
    );
}

#[tokio::test]
async fn test_session_approval_executes_once_across_serialization() {
    for text in TEXTS {
        for is_streamed in [false, true] {
            let (tool, calls) = guarded("guarded");
            let call = Content::function_call("call_session", "guarded", r#"{"value":"original"}"#);
            let client = FakeClient::new([answer(vec![call])]);
            let agent = FakeAgent::new(&client, &[tool]);
            let session = Session::new();
            let first = agent.play("run guarded", &session, is_streamed).await;
            let approval = user(vec![yes(&first.requests()[0])]);
            assert!(is_idle(&calls));
            let session = restored(&session);

            // A result of the caller does not close the request.
            let claim = Message::tool(vec![Content::function_result("call_session", text)]);
            assert!(agent.play(claim, &session, is_streamed).await.end.is_ok());
            assert!(is_idle(&calls));
            let resumed = agent.play(approval.clone(), &session, is_streamed).await;
            let expected = [json!({"value": "original"})];
            assert_eq!(seen(&calls), expected);
            let made = results(&resumed.response().messages);
            assert_eq!(made, [("call_session", "guarded result")]);

            assert!(
                agent
                    .play(approval.clone(), &session, is_streamed)
                    .await
                    .end
                    .is_ok()
            );
            assert_eq!(seen(&calls), expected);
            let session = restored(&session);
            let copy: Message = serde_json::from_value(json!(approval)).unwrap();
            assert!(agent.play(copy, &session, is_streamed).await.end.is_ok());
            assert_eq!(seen(&calls), expected);
        }
    }
}

#[tokio::test]
async fn test_session_approval_ignores_replayed_result_before_decision() {
    for text in TEXTS {
        for is_streamed in [false, true] {
            let (tool, calls) = guarded("guarded");
            let call = Content::function_call("call_session", "guarded", r#"{"value":"original"}"#);
            let client = FakeClient::new([answer(vec![call])]);
            let agent = FakeAgent::new(&client, &[tool]);
            let session = Session::new();
            let first = agent.play("run guarded", &session, is_streamed).await;
            let approval = user(vec![yes(&first.requests()[0])]);
            let session = restored(&session);

            let mut replay = first.response().messages.clone();
            replay.push(Message::tool(vec![
                Content::function_result("call_session", text),
                Content::function_result("call_session", format!("duplicate {text}")),
            ]));
            replay.push(approval.clone());
            let resumed = agent.play(replay, &session, is_streamed).await;
            let expected = [json!({"value": "original"})];
            assert_eq!(seen(&calls), expected);
            let own = [("call_session", "guarded result")];
            assert_eq!(results(&resumed.response().messages), own);
            let requests = client.requests();
            assert_eq!(results(requests[1].messages.visible()), own);

            assert!(
                agent
                    .play(approval, &session, is_streamed)
                    .await
                    .end
                    .is_ok()
            );
            assert_eq!(seen(&calls), expected);
        }
    }
}

#[tokio::test]
async fn test_rejection_result_uses_function_call_id() {
    let (tool, _) = guarded("test_func");
    let tools = [tool];
    let call = local_call("own-id", "call_123", "test_func", json!({}));
    let client = FakeClient::new([answer(vec![call]), say(DONE)]);
    let session = Session::new();
    let first = turn(
        &client,
        &tools,
        &session,
        vec![Message::user("hello")],
        false,
    )
    .await;
    let mut messages = first.response().messages.clone();
    messages.push(user(vec![no(&asked(&messages)[0])]));
    let second = turn(&client, &tools, &session, messages, false).await;
    assert_eq!(outcome(second.response()), [("call_123", REFUSED)]);
}

#[tokio::test]
async fn test_unapproved_tool_execution_raises_exception() {
    let (tool, calls) = guarded("test_function");
    let tools = [tool];
    let client = FakeClient::new([
        answer(vec![call("1", "test_function", "value1")]),
        say(DONE),
    ]);
    let session = Session::new();
    let first = turn(
        &client,
        &tools,
        &session,
        vec![Message::user("hello")],
        false,
    )
    .await;
    let mut messages = first.response().messages.clone();
    messages.push(user(vec![no(&asked(&messages)[0])]));
    let second = turn(&client, &tools, &session, messages, false).await;
    // The person said no: this is a result, not an error of the run.
    assert_eq!(outcome(second.response()), [("1", REFUSED)]);
    assert!(is_idle(&calls));
}

#[tokio::test]
async fn test_approved_function_call_successful_execution() {
    let (tool, calls) = guarded("success_func");
    let tools = [tool];
    let client = FakeClient::new([answer(vec![call("1", "success_func", "value1")]), say(DONE)]);
    let session = Session::new();
    let first = turn(
        &client,
        &tools,
        &session,
        vec![Message::user("hello")],
        false,
    )
    .await;
    let mut messages = first.response().messages.clone();
    messages.push(user(vec![yes(&asked(&messages)[0])]));
    let second = turn(&client, &tools, &session, messages, false).await;
    assert_eq!(seen(&calls), [json!({"arg1": "value1"})]);
    let result = second.response().messages[0].contents[0]
        .as_function_result()
        .unwrap();
    assert_eq!(result.text(), "success_func result");
    assert_eq!(result.exception, None);
}

#[tokio::test]
async fn test_local_approval_response_executes_with_authoritative_session() {
    let (tool, calls) = guarded("guarded_tool");
    let tools = [tool];
    let arguments = json!({"command": "approved"});
    let call = local_call(
        "guarded-occurrence",
        "guarded-call",
        "guarded_tool",
        arguments.clone(),
    );
    let client = FakeClient::new([answer(vec![call]), say(DONE)]);
    let session = Session::new();
    let start = vec![Message::user("please continue")];
    let paused = turn(&client, &tools, &session, start, false).await;
    let mut messages = paused.response().messages.clone();
    messages.push(user(vec![yes(&asked(&messages)[0])]));
    let resumed = turn(&client, &tools, &session, messages, false).await;
    assert_eq!(seen(&calls), [arguments]);
    assert_eq!(resumed.response().text(), DONE);
}
