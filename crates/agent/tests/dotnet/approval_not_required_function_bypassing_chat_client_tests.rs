//! A person is asked only about the calls that need it. The others wait in the session.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{AgentResponseUpdate, Content, Message, Role, UsageDetails};
use agent_framework_core::{AgentExt as _, Session, Tool, keys};
use agent_framework_testkit::{
    FakeClient, Reply, answer, broken_pair, in_time, reloaded, results, say, tool, update,
};
use futures_util::StreamExt as _;

use crate::support::{call, decide, last, left_in, play, questions, waiting};

fn plain() -> Tool {
    tool("plainTool", &[], |_| "plain".to_owned())
}

fn gated() -> Tool {
    tool("gatedTool", &[], |_| "gated".to_owned()).needs_approval()
}

fn agent(client: &FakeClient, tools: &[Tool]) -> ChatAgent {
    let agent = ChatAgent::builder(client.clone()).tools(tools.to_vec());
    agent.build().unwrap()
}

fn both() -> Vec<Content> {
    vec![call("call1", "plainTool"), call("call2", "gatedTool")]
}

/// The names of the tools that a person is asked about.
fn asked(questions: &[Content]) -> Vec<&str> {
    let requests = questions.iter().filter_map(Content::as_approval_request);
    let calls = requests.map(|request| request.function_call.as_function_call().unwrap());
    calls.map(|call| call.name.as_str()).collect()
}

/// Streams a run and gives its parts.
async fn updates(agent: &ChatAgent, session: &Session) -> Vec<AgentResponseUpdate> {
    let stream = agent.run("go").session(session).stream();
    let updates = in_time(stream.collect::<Vec<_>>()).await;
    updates.into_iter().map(Result::unwrap).collect()
}

#[tokio::test]
async fn get_response_async_no_session_passes_through_without_bypassing_async() {
    for is_streamed in [false, true] {
        let tools = [plain(), gated()];
        let client = FakeClient::new([answer(both())]);
        let agent = agent(&client, &tools);
        let paused = play(agent.run("go"), is_streamed).await.unwrap();
        assert_eq!(asked(&questions(&paused)), ["plainTool", "gatedTool"]);
        assert_eq!(tools.map(|tool| tool.call_count()), [0, 0]);
        assert_eq!(client.calls(), 1);
    }
}

#[tokio::test]
async fn get_response_async_unknown_tool_treated_as_approval_required_async() {
    let tools = [plain(), gated()];
    let batch = vec![call("call1", "unknown"), call("call2", "gatedTool")];
    let client = FakeClient::new([answer(batch), say("done")]);
    let agent = agent(&client, &tools);
    let session = Session::new();
    let paused = play(agent.run("go").session(&session), false)
        .await
        .unwrap();
    assert_eq!(asked(&questions(&paused)), ["unknown", "gatedTool"]);
    assert_eq!(tools.map(|tool| tool.call_count()), [0, 0]);
}

#[tokio::test]
async fn get_streaming_response_async_mixed_approval_filters_approval_not_required_items_async() {
    let client = FakeClient::new([answer(both())]);
    let agent = agent(&client, &[plain(), gated()]);
    let updates = updates(&agent, &Session::new()).await;
    let parts: Vec<Content> = updates
        .into_iter()
        .flat_map(|update| update.contents)
        .collect();
    assert_eq!(asked(&parts), ["gatedTool"]);
}

#[tokio::test]
async fn get_streaming_response_async_mixed_approval_stores_auto_approved_in_session_async() {
    let tools = [plain(), gated()];
    let client = FakeClient::new([answer(both()), say("done")]);
    let session = Session::new();
    let paused = agent(&client, &tools).run("go").session(&session).stream();
    let paused = in_time(paused.finish()).await.unwrap();
    // Only the saved session knows the hidden call.
    let session = reloaded(&session);
    let agent = agent(&client, &tools);
    let done = agent.run(decide(&paused, true)).session(&session);
    assert_eq!(play(done, true).await.unwrap().text(), "done");
    let expected = [("call1", "plain"), ("call2", "gated")];
    let request = last(&client);
    assert_eq!(results(request.messages.visible()), expected);
    assert_eq!(tools.map(|tool| tool.call_count()), [1, 1]);
}

#[tokio::test]
async fn get_streaming_response_async_update_with_auto_approved_and_usage_still_surfaces_usage_async()
 {
    let usage = UsageDetails::new()
        .with(UsageDetails::INPUT, 9)
        .with(UsageDetails::OUTPUT, 4)
        .with(UsageDetails::TOTAL, 13);
    let mut parts = both();
    parts.push(Content::usage(usage.clone()));
    let client = FakeClient::new([Reply::Updates(vec![update(parts)])]);
    let agent = agent(&client, &[plain(), gated()]);
    let run = agent.run("go").session(&Session::new()).stream();
    let paused = in_time(run.finish()).await.unwrap();
    assert_eq!(asked(&questions(&paused)), ["gatedTool"]);
    assert_eq!(paused.usage_details, Some(usage));
}

#[tokio::test]
async fn get_response_async_next_request_clears_stored_after_injection_async() {
    let tools = [plain(), gated()];
    let client = FakeClient::new([answer(both()), say("done"), say("again")]);
    let agent = agent(&client, &tools);
    let session = Session::new();
    let paused = play(agent.run("go").session(&session), false).await;
    let decision = decide(&paused.unwrap(), true);
    for _ in 0..2 {
        let run = agent.run(decision.clone()).session(&session);
        let _ = play(run, false).await;
    }
    play(agent.run("next").session(&session), false)
        .await
        .unwrap();
    assert_eq!(tools.map(|tool| tool.call_count()), [1, 1]);
    let request = last(&client);
    assert_eq!(broken_pair(request.messages.visible()), None);
    let expected = [("call1", "plain"), ("call2", "gated")];
    assert_eq!(results(request.messages.visible()), expected);
}

#[tokio::test]
async fn get_response_async_stored_request_tool_no_longer_available_rejects_instead_of_approving_async()
 {
    let (plain, gated) = (plain(), gated());
    let other = tool("otherTool", &[], |_| "other".to_owned());
    let client = FakeClient::new([answer(both()), say("done")]);
    let session = Session::new();
    let before = agent(&client, &[plain.clone(), gated.clone()]);
    let paused = play(before.run("go").session(&session), false).await;
    let after = agent(&client, &[gated.clone(), other.clone()]);
    let run = after.run(decide(&paused.unwrap(), true)).session(&session);
    assert_eq!(play(run, false).await.unwrap().text(), "done");
    assert_eq!((plain.call_count(), other.call_count()), (0, 0));
    let request = last(&client);
    assert_eq!(broken_pair(request.messages.visible()), None);
    let results = results(request.messages.visible());
    let ids: Vec<_> = results.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, ["call1", "call2"]);
    assert!(results[0].1.contains("Error"), "{results:?}");
}

async fn passes_a_text_on(is_streamed: bool) {
    let client = FakeClient::new([say("Hello")]);
    let agent = agent(&client, &[plain(), gated()]);
    let session = Session::new();
    let answer = play(agent.run("go").session(&session), is_streamed).await;
    let answer = answer.unwrap();
    assert_eq!(answer.messages.len(), 1);
    assert_eq!(answer.text(), "Hello");
    assert_eq!(left_in(&session), [""; 0]);
}

#[tokio::test]
async fn get_response_async_no_approval_content_passes_through_unchanged_async() {
    passes_a_text_on(false).await;
}

#[tokio::test]
async fn get_streaming_response_async_no_approval_content_passes_through_unchanged_async() {
    passes_a_text_on(true).await;
}

/// The agent hides a call and with it perhaps a whole message. A message that was empty before stays.
#[tokio::test]
async fn get_response_async_pre_existing_empty_message_is_preserved_async() {
    let mut reply = say("Hello");
    let empty = Message::new(Role::ASSISTANT, Vec::<Content>::new());
    reply.messages.insert(0, empty);
    let client = FakeClient::new([reply]);
    let agent = agent(&client, &[plain(), gated()]);
    let run = agent.run("go").session(&Session::new());
    let answer = play(run, false).await.unwrap();
    assert_eq!(answer.messages.len(), 2);
    assert_eq!(answer.messages[0].contents, []);
    assert_eq!(answer.messages[1].text(), "Hello");
}

#[tokio::test]
async fn get_response_async_passes_usage_through_unchanged_async() {
    let usage = UsageDetails::new()
        .with(UsageDetails::INPUT, 11)
        .with(UsageDetails::OUTPUT, 7)
        .with(UsageDetails::TOTAL, 18);
    let mut reply = say("Hello");
    reply.usage_details = Some(usage.clone());
    let client = FakeClient::new([reply]);
    let agent = agent(&client, &[plain(), gated()]);
    let run = agent.run("go").session(&Session::new());
    let answer = play(run, false).await.unwrap();
    assert_eq!(answer.usage_details, Some(usage));
}

/// A person answers one of two questions. The hidden call and the other question still wait.
#[tokio::test]
async fn remove_settled_auto_approvals_removes_only_settled_calls() {
    let (plain, gated) = (plain(), gated());
    let mut batch = both();
    batch.push(call("call3", "gatedTool"));
    let client = FakeClient::new([answer(batch), say("done")]);
    let agent = agent(&client, &[plain.clone(), gated.clone()]);
    let session = Session::new();
    let paused = play(agent.run("go").session(&session), false).await;
    let mut first = decide(&paused.unwrap(), true);
    let second = Message::new(Role::USER, vec![first.contents.pop().unwrap()]);
    let waits = play(agent.run(first).session(&session), false).await;
    assert_eq!(client.calls(), 1);
    assert_eq!(questions(&waits.unwrap()).len(), 1);
    assert_eq!(left_in(&session), [keys::APPROVALS]);
    let done = play(agent.run(second).session(&session), false).await;
    assert_eq!(done.unwrap().text(), "done");
    assert_eq!((plain.call_count(), gated.call_count()), (1, 2));
}

/// As in Python, an empty record stays. It names no call.
#[tokio::test]
async fn remove_settled_auto_approvals_all_settled_removes_state() {
    let client = FakeClient::new([answer(both()), say("done")]);
    let agent = agent(&client, &[plain(), gated()]);
    let session = Session::new();
    let paused = play(agent.run("go").session(&session), false).await;
    assert!(waiting(&session).contains("call1"));
    let run = agent.run(decide(&paused.unwrap(), true)).session(&session);
    play(run, false).await.unwrap();
    assert!(!waiting(&session).contains("call"));
}
