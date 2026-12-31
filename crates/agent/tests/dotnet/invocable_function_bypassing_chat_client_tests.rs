//! The host answers one call of a batch, and the agent keeps the other one.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{ChatResponse, Content, Message, Role};
use agent_framework_core::{AgentExt as _, Session, Tool};
use agent_framework_testkit::{
    FakeClient, answer, broken_pair, in_time, reloaded, results, say, tool,
};
use futures_util::StreamExt as _;
use serde_json::json;

use crate::support::{call, last, left_in, play};

fn backend() -> Tool {
    tool("backend", &[], |_| "from the backend".to_owned())
}

fn frontend() -> Tool {
    Tool::declaration("frontend", "", json!({"type": "object"}))
}

fn agent(client: &FakeClient, tools: &[Tool]) -> ChatAgent {
    let agent = ChatAgent::builder(client.clone()).tools(tools.to_vec());
    agent.build().unwrap()
}

fn client() -> FakeClient {
    let batch = vec![call("call1", "backend"), call("call2", "frontend")];
    FakeClient::new([answer(batch), say("done")])
}

fn shown() -> Message {
    Message::new(Role::TOOL, vec![Content::function_result("call2", "shown")])
}

#[tokio::test]
async fn get_streaming_response_async_mixed_calls_removes_and_stores_invocable_call_async() {
    let (client, backend) = (client(), backend());
    let agent = agent(&client, &[backend.clone(), frontend()]);
    let session = Session::new();
    let stream = agent.run("go").session(&session).stream();
    let updates: Vec<_> = in_time(stream.collect::<Vec<_>>()).await;
    let parts = updates
        .into_iter()
        .flat_map(|update| update.unwrap().contents);
    let requests = parts.filter(|part| part.user_input_request);
    let asked = requests.map(|part| part.as_function_call().unwrap().call_id.clone());
    assert_eq!(asked.collect::<Vec<_>>(), ["call2"]);
    assert_eq!(backend.call_count(), 0);

    let session = reloaded(&session);
    let done = play(agent.run(shown()).session(&session), true).await;
    assert_eq!(done.unwrap().text(), "done");
    assert_eq!(backend.call_count(), 1);
    let expected = [("call1", "from the backend"), ("call2", "shown")];
    let request = last(&client);
    assert_eq!(results(request.messages.visible()), expected);
}

#[tokio::test]
async fn get_response_async_duplicate_tool_names_preserves_pending_calls_for_retry_async() {
    for is_streamed in [false, true] {
        let (client, backend) = (client(), backend());
        let agent = agent(&client, &[backend.clone(), frontend()]);
        let session = Session::new();
        let paused = play(agent.run("go").session(&session), is_streamed).await;
        paused.unwrap();

        let twice = agent.run(shown()).session(&session);
        let twice = twice.tool(tool("backend", &[], |_| "another".to_owned()));
        play(twice, is_streamed).await.unwrap_err();
        assert_eq!((client.calls(), backend.call_count()), (1, 0));

        let done = play(agent.run(shown()).session(&session), is_streamed).await;
        assert_eq!(done.unwrap().text(), "done");
        let _ = play(agent.run(shown()).session(&session), is_streamed).await;
        assert_eq!(backend.call_count(), 1);
        let request = last(&client);
        assert_eq!(broken_pair(request.messages.visible()), None);
    }
}

/// Nothing waits for the host, so the session has only the conversation.
async fn leaves_nothing(replies: Vec<ChatResponse>, is_streamed: bool, runs: u32) {
    let backend = backend();
    let count = replies.len();
    let client = FakeClient::new(replies);
    let agent = agent(&client, &[backend.clone(), frontend()]);
    let session = Session::new();
    let done = play(agent.run("go").session(&session), is_streamed).await;
    let done = done.unwrap();
    assert_eq!(done.text(), "Hello");
    assert!(
        !done
            .messages
            .iter()
            .flat_map(|one| &one.contents)
            .any(|part| part.user_input_request)
    );
    assert_eq!((client.calls(), backend.call_count()), (count, runs));
    assert_eq!(left_in(&session), [""; 0]);
}

#[tokio::test]
async fn get_response_async_no_function_calls_passes_through_unchanged_async() {
    leaves_nothing(vec![say("Hello")], false, 0).await;
}

#[tokio::test]
async fn get_streaming_response_async_no_function_calls_passes_through_unchanged_async() {
    leaves_nothing(vec![say("Hello")], true, 0).await;
}

#[tokio::test]
async fn get_response_async_only_invocable_calls_passes_through_unchanged_async() {
    let calls = answer(vec![call("call1", "backend")]);
    leaves_nothing(vec![calls, say("Hello")], false, 1).await;
}

#[tokio::test]
async fn get_streaming_response_async_invocable_only_passes_through_without_bypassing_async() {
    let calls = answer(vec![call("call1", "backend"), call("call2", "backend")]);
    leaves_nothing(vec![calls, say("Hello")], true, 2).await;
}
