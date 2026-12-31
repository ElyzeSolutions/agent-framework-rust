//! One answer of the model has a call for a person and a call for the host.

use agent_framework_core::types::Content;
use agent_framework_core::{Session, Tool};
use agent_framework_testkit::{FakeAgent, FakeClient, Play, answer, options, restored, say};
use serde_json::json;

use super::super::empty_call;
use super::{
    DONE, asked, guarded, host_result, host_tool, id_of, is_idle, local_call, seen, user, yes,
};

/// The calls that the caller must run: their framework ids and their `call_id`.
fn host_calls(contents: &[Content]) -> Vec<(&str, &str)> {
    let waiting = contents.iter().filter(|content| content.user_input_request);
    let calls = waiting.filter_map(Content::as_function_call);
    calls
        .map(|call| (call.id.as_deref().unwrap(), call.call_id.as_str()))
        .collect()
}

#[tokio::test]
async fn test_mixed_batch_returns_approval_and_host_pause_in_model_order() {
    for is_approval_first in [true, false] {
        let (tool, calls) = guarded("approval_func");
        let tools = [tool, host_tool("host_func")];
        let mut batch = vec![
            local_call(
                "approval-occurrence",
                "approval",
                "approval_func",
                json!({}),
            ),
            local_call("host-occurrence", "host", "host_func", json!({})),
        ];
        let mut expected = ["function_approval_request", "function_call"];
        if !is_approval_first {
            batch.reverse();
            expected.reverse();
        }
        let client = FakeClient::new([answer(batch)]);
        let session = Session::new();
        let play = Play::new(&client, options(&tools)).session(&session);
        let end = play.stream().await;
        assert_eq!(end.kinds().split_off(end.kinds().len() - 2), expected);
        let contents: Vec<Content> = end.contents().cloned().collect();
        assert_eq!(host_calls(&contents), [("host-occurrence", "host")]);
        assert!(is_idle(&calls));
        assert_eq!(client.calls(), 1);
    }
}

#[tokio::test]
async fn test_mixed_batch_requires_complete_responses_before_execution() {
    let (tool, calls) = guarded("approval_func");
    let tools = [tool, host_tool("host_func")];
    let value = json!({"value": "expected"}).to_string();
    let client = FakeClient::new([
        answer(vec![
            empty_call("host", "host_func"),
            Content::function_call("approval", "approval_func", value),
        ]),
        say(DONE),
    ]);
    let agent = FakeAgent::new(&client, &tools);
    let session = Session::new();
    let first = agent.play("run both", &session, false).await;
    let request = asked(&first.response().messages).remove(0);
    let waiting = first.requests();
    let hosts = host_calls(&waiting);

    let partial = agent.play(user(vec![yes(&request)]), &session, false).await;
    assert_eq!(partial.response().messages, []);
    assert!(is_idle(&calls));

    let session = restored(&session);
    let (id, call_id) = hosts[0];
    let result = host_result(Some(id), call_id, "host result");
    let last = agent.play(user(vec![result]), &session, false).await;
    assert_eq!(last.response().text(), DONE);
    assert_eq!(seen(&calls), [json!({"value": "expected"})]);
}

#[tokio::test]
async fn test_sequential_mixed_batch_preserves_approval_and_host_model_order() {
    let tools: [Tool; 2] = [guarded("approval_func").0, host_tool("host_func")];
    let client = FakeClient::new([
        answer(vec![
            local_call(
                "approval-occurrence",
                "approval",
                "approval_func",
                json!({}),
            ),
            local_call("host-occurrence", "host", "host_func", json!({})),
        ]),
        say(DONE),
    ]);
    let agent = FakeAgent::new(&client, &tools).config(|config| config.is_parallel = false);
    let session = Session::new();
    let first = agent.play("run both", &session, false).await;
    let request = asked(&first.response().messages).remove(0);
    assert_eq!(id_of(&request), "approval-occurrence");
    let result = host_result(Some("host-occurrence"), "host", "host result");
    let input = user(vec![yes(&request), result]);
    let last = agent.play(input, &session, false).await;
    assert_eq!(last.response().text(), DONE);
    let requests = client.requests();
    let sent = agent_framework_testkit::results(requests[1].messages.visible());
    let expected = [
        ("approval", "approval_func result"),
        ("host", "host result"),
    ];
    assert_eq!(sent, expected);
}
