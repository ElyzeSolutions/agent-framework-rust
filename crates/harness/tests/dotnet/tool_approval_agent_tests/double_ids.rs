//! Two requests with one id. Nobody could say which call an answer means.

use agent_framework_core::types::Content;
use agent_framework_core::{AgentExt as _, MiddlewareSet, RunRequest};
use agent_framework_harness::ToolApproval;
use agent_framework_testkit::{AgentPlayed, play_agent, update};

use super::{always, rules};
use crate::talk::{Talk, empty_call, guarded};

/// A request that the service of the model made, with its own id.
fn hosted(id: &str, call_id: &str, name: &str) -> Content {
    let mut call = empty_call(call_id, name);
    let body = call.as_function_call_mut().unwrap();
    body.hosted = true;
    body.server_name = Some("server".to_owned());
    Content::approval_request(id, call)
}

/// The run must fail. The reader must not have seen a request.
async fn fails(talk: &Talk) -> String {
    let mut request = RunRequest::new("Go");
    request.session = Some(talk.session.clone());
    let played: AgentPlayed = play_agent(&talk.agent, request, talk.is_streamed).await;
    let kinds = played.kinds();
    assert!(!kinds.concat().contains(&"function_approval_request"));
    played.end.unwrap_err().to_string()
}

fn double(second: &str) -> [Content; 2] {
    [
        hosted("same", "call1", "secret_tool"),
        hosted("same", "call2", second),
    ]
}

#[tokio::test]
async fn run_async_different_calls_with_same_request_id_throws_async() {
    let talk = Talk::new(guarded("local", "x"), ToolApproval::new());
    talk.calls(double("other_tool"));
    let error = fails(&talk).await;
    assert!(error.contains("same"), "{error}");
    assert!(!error.contains("tool"), "{error}");
}

#[tokio::test]
async fn run_async_equivalent_calls_with_same_request_id_throws_async() {
    let talk = Talk::new(guarded("local", "x"), ToolApproval::new());
    talk.calls(double("secret_tool"));
    let error = fails(&talk).await;
    assert!(error.contains("same"), "{error}");
}

#[tokio::test]
async fn run_streaming_async_different_calls_with_same_request_id_throws_before_yield_async() {
    let talk = Talk::new(guarded("local", "x"), ToolApproval::new()).streamed(true);
    let [first, second] = double("other_tool");
    talk.then(vec![update(vec![first]), update(vec![second])]);
    let error = fails(&talk).await;
    assert!(error.contains("same"), "{error}");
}

#[tokio::test]
async fn run_streaming_async_capped_updates_with_multiple_duplicate_ids_invalidates_all_async() {
    let approval = ToolApproval::new().approve_if(|call| call.name == "auto");
    let talk = Talk::new(guarded("auto", "x"), approval).streamed(true);
    let first = [hosted("id-a", "call-a", "a"), hosted("id-b", "call-b", "b")];
    let second = [
        hosted("id-a", "again-a", "x"),
        hosted("id-b", "again-b", "y"),
    ];
    talk.calls([empty_call("call0", "auto")]);
    talk.then(vec![update(first.to_vec()), update(second.to_vec())]);
    let error = fails(&talk).await;
    assert!(error.contains("id-a"), "{error}");
    // None of them can be answered.
    let later =
        Talk::build(|agent| agent.middleware(MiddlewareSet::new().with_agent(ToolApproval::new())));
    later.says("ok");
    let answers = first.iter().chain(&second).map(always).collect();
    let run = later.agent.run(crate::talk::user(answers));
    let answer = run.session(&talk.session).await.unwrap();
    assert_eq!(answer.text(), "ok");
    assert_eq!(rules(&talk.session), []);
    let sent = later.last_request();
    assert_eq!(crate::talk::count(&sent, "function_approval_response"), 0);
    later.calls([hosted("next-a", "next-call", "a")]);
    let run = later.agent.run("again").session(&talk.session);
    let answer = run.await.unwrap();
    assert_eq!(answer.user_input_requests().count(), 1);
}
