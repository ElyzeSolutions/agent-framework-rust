//! A text next to an answer must not break the resumed run or a later one: a service refuses a message between a call and its
//! result. The agent has the same tests with its own stores.

use std::collections::HashSet;

use agent_framework_core::types::{Content, ErrorKind, Message, Role};
use agent_framework_core::{ChatRequest, ClientInfo, Session, Tool};
use agent_framework_engine::answer_to;
use agent_framework_testkit::{FakeAgent, FakeClient, TestAgent, answer, contents, restored, say};
use serde_json::json;

use super::{call, gives};

/// Checks a request as a strict service does: each call has one result directly behind it, and nothing is empty.
fn check(request: &ChatRequest) {
    let mut open: HashSet<&str> = HashSet::new();
    for message in request.messages.visible() {
        assert_ne!(message.contents.len(), 0);
        for content in &message.contents {
            if let Some(call) = content.as_function_call() {
                assert!(open.insert(&call.call_id), "two calls {}", call.call_id);
            } else if let Some(result) = content.as_function_result() {
                assert!(open.remove(result.call_id.as_str()), "{}", result.call_id);
            } else {
                assert!(open.is_empty(), "{} before a result", content.type_name());
            }
        }
    }
    assert!(open.is_empty(), "no result for {open:?}");
}

fn user(contents: Vec<Content>) -> Message {
    Message::new(Role::USER, contents)
}

/// The ways to send an answer together with a text.
fn inputs(answer: &Content) -> [Vec<Message>; 4] {
    let note = Content::text("note");
    [
        vec![user(vec![answer.clone(), note.clone()])],
        vec![user(vec![note.clone(), answer.clone()])],
        vec![user(vec![answer.clone()]), user(vec![note.clone()])],
        vec![user(vec![note]), user(vec![answer.clone()])],
    ]
}

/// Resumes in each way, and then goes on for three turns.
async fn goes_on(tools: &[Tool], calls: Vec<Content>, reply: fn(&Content) -> Content) {
    for is_streamed in [false, true] {
        for way in 0..4 {
            let turns = [say("done"), say("1"), say("2"), say("3")];
            let client = FakeClient::new(std::iter::once(answer(calls.clone())).chain(turns));
            let agent = FakeAgent::new(&client, tools);
            let session = Session::new();
            let first = agent.play("go", &session, is_streamed).await;
            let mut session = restored(&session);
            let input = inputs(&reply(&first.requests()[0]))[way].clone();
            let resumed = agent.play(input, &session, is_streamed).await;
            assert_eq!(resumed.response().text(), "done");
            for turn in ["1", "2", "3"] {
                session = restored(&session);
                let later = agent.play("next", &session, is_streamed).await;
                assert_eq!(later.response().text(), turn);
            }
            client.requests().iter().for_each(check);
        }
    }
}

#[tokio::test]
async fn a_text_beside_an_approval_leaves_a_valid_conversation() {
    let guarded = gives("guarded", "ok").needs_approval();
    let yes = |request: &Content| request.to_approval_response(true).unwrap();
    goes_on(
        std::slice::from_ref(&guarded),
        vec![call("c1", "guarded")],
        yes,
    )
    .await;
    assert_eq!(guarded.call_count(), 8);
}

#[tokio::test]
async fn a_text_beside_a_result_of_the_host_leaves_a_valid_conversation() {
    let local = gives("local", "ok");
    let host = Tool::declaration("host", "", json!({"type": "object"}));
    let calls = vec![call("h1", "host"), call("l1", "local")];
    let reply = |request: &Content| answer_to(request, "host result").unwrap();
    goes_on(&[local.clone(), host.clone()], calls.clone(), reply).await;
    assert_eq!(local.call_count(), 8);
    let local = gives("local", "ok").immediate();
    goes_on(&[local.clone(), host], calls, reply).await;
    assert_eq!(local.call_count(), 8);
}

/// The usual tool waits for the host. An immediate one runs, and the caller sees its result before the host answers.
#[tokio::test]
async fn an_immediate_tool_does_not_wait_for_the_host() {
    let host = Tool::declaration("host", "", json!({"type": "object"}));
    for is_immediate in [false, true] {
        let local = gives("local", "ok");
        let local = if is_immediate {
            local.immediate()
        } else {
            local
        };
        let calls = vec![call("h1", "host"), call("l1", "local")];
        let client = FakeClient::new([answer(calls), say("done")]);
        let agent = FakeAgent::new(&client, &[local.clone(), host.clone()]);
        let played = agent.play("go", &Session::new(), true).await;
        let messages = played.response().messages.iter();
        let mut contents = messages.flat_map(|message| &message.contents);
        let has_result = contents.any(|content| content.as_function_result().is_some());
        assert_eq!(has_result, is_immediate);
        assert_eq!(local.call_count(), u32::from(is_immediate));
        assert_eq!(client.calls(), 1);
    }
}

/// The service has no streams, so the model could not answer after the tool. The person can still go on with a whole answer.
#[tokio::test]
async fn a_service_without_streams_refuses_a_stream_before_the_approved_tool() {
    let guarded = gives("guarded", "ok").needs_approval();
    let info = ClientInfo {
        has_no_streams: true,
        ..ClientInfo::default()
    };
    let ask = answer(vec![call("c1", "guarded")]);
    let client = FakeClient::new([ask, say("done")]).with_info(info);
    let agent = TestAgent::with_history(&client, std::slice::from_ref(&guarded));
    let session = Session::new();
    let asked = agent.run(&session, ["go"], false).await;
    let asked = contents(&asked.response().messages).into_iter();
    let asked = asked.filter(|content| content.user_input_request);
    let yes: Vec<_> = asked
        .map(|request| request.to_approval_response(true).unwrap())
        .collect();
    let yes = vec![Message::new(Role::USER, yes)];
    let refused = agent.run(&session, yes.clone(), true).await;
    let error = refused.end.err().unwrap();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert_eq!((guarded.call_count(), client.calls()), (0, 1));
    let played = agent.run(&session, yes, false).await;
    assert_eq!(played.response().text(), "done");
    assert_eq!(guarded.call_count(), 1);
}
