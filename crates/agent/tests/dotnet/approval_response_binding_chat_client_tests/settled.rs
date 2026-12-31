//! Which questions stay in the session.

use super::*;
use crate::support::{left_in, waiting};

#[tokio::test]
async fn get_response_async_no_approval_content_passes_through_unchanged_async() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([say("Hello")]);
        let agent = agent(&client, &[guarded("toolA")]);
        let session = Session::new();
        let answer = play(agent.run("Hi").session(&session), is_streamed).await;
        assert_eq!(answer.unwrap().text(), "Hello");
        assert_eq!(sent(&client), ["Hi"]);
        assert_eq!(left_in(&session), [""; 0]);
    }
}

/// An old decision, whose question nobody knows, is next to a new text. No tool runs, and the text stays in its place.
#[tokio::test]
async fn prepare_approval_messages_no_answers_to_move_returns_original_list() {
    let tool_a = guarded("toolA");
    let client = FakeClient::default();
    let agent = agent(&client, std::slice::from_ref(&tool_a));
    let old = request("old-request", call("old-call", "toolA"));
    let old = old.to_approval_response(false).unwrap();
    let mixed = user(vec![old, Content::text("New question")]);
    let input = vec![Message::user("Before"), mixed];
    let run = agent.run(input.clone()).session(&Session::new());
    play(run, false).await.unwrap();
    assert_eq!(tool_a.call_count(), 0);
    let expected = ["user:text:Before", "user:text:New question"];
    assert_eq!(describe(last(&client).messages.visible()), expected);
}

/// Two questions of one answer, and a message that says yes to both.
async fn ask_two() -> (ChatAgent, Session, Message) {
    let batch = vec![call("call1", "toolA"), call("call2", "toolB")];
    let client = FakeClient::new([answer(batch), say("done")]);
    let agent = agent(&client, &[guarded("toolA"), guarded("toolB")]);
    let session = Session::new();
    let asked = play(agent.run("go").session(&session), false).await;
    let decision = decide(&asked.unwrap(), true);
    let waiting = waiting(&session);
    assert!(waiting.contains("call1") && waiting.contains("call2"));
    (agent, session, decision)
}

#[tokio::test]
async fn remove_settled_pending_approval_requests_removes_only_settled_requests_async() {
    let (agent, session, mut decision) = ask_two().await;
    let second = user(vec![decision.contents.pop().unwrap()]);
    let asked = play(agent.run(decision).session(&session), false).await;
    let asked = questions(&asked.unwrap());
    let calls = asked.iter().filter_map(Content::as_approval_request);
    let calls = calls.map(|one| one.function_call.as_function_call().unwrap());
    assert_eq!(calls.map(|one| &one.call_id).collect::<Vec<_>>(), ["call2"]);
    let done = play(agent.run(second).session(&session), false).await;
    assert_eq!(done.unwrap().text(), "done");
}

/// As in Python, an empty record stays. It names no call.
#[tokio::test]
async fn remove_settled_pending_approval_requests_all_settled_removes_state_async() {
    let (agent, session, decision) = ask_two().await;
    let done = play(agent.run(decision).session(&session), false).await;
    assert_eq!(done.unwrap().text(), "done");
    assert!(!waiting(&session).contains("call"));
}
