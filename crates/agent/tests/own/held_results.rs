//! Results that a workflow keeps until the answer of a computer comes.

use agent_framework_agent::{ChatAgent, SessionHistory};
use agent_framework_core::types::{Content, FunctionCall, Message};
use agent_framework_core::{Agent as _, History, HistoryStore as _, RunRequest, Session, keys};
use agent_framework_testkit::{FakeClient, answer, tool};
use serde_json::json;

fn call(id: &str) -> Content {
    let mut call = FunctionCall::new("same-id", "compute", "{}");
    call.id = Some(id.to_owned());
    call.into()
}

/// The kinds of all contents that a store has after a run in a workflow.
async fn kept(store: &str, session: &Session) -> Vec<String> {
    let messages: Vec<Message> = SessionHistory::with_id(store).load(session).await.unwrap();
    let contents = messages.iter().flat_map(|message| &message.contents);
    contents
        .map(|content| content.type_name().to_owned())
        .collect()
}

#[tokio::test]
async fn only_the_history_for_the_model_leaves_out_what_the_workflow_keeps() {
    let screenshot = vec![json!({"type": "screenshot"})];
    let computer = Content::computer_call("computer-item", "computer-call", screenshot).unwrap();
    // The first turn is over. Its result must stay, also with the same `call_id`.
    let client = FakeClient::new([
        answer(vec![call("one")]),
        answer(vec![call("two"), computer]),
    ]);
    let agent = ChatAgent::builder(client)
        .tools(tool("compute", &[], |_| "done".to_owned()))
        .provider(History::new(SessionHistory::with_id("model")))
        .provider(History::new(SessionHistory::with_id("audit")).write_only())
        .build()
        .unwrap();
    let session = Session::new();
    session.set(keys::DEFERRED_RESULTS, true);
    let mut request = RunRequest::new(vec![Message::user("Use both")]);
    request.session = Some(session.clone());
    agent.respond(request).finish().await.unwrap();

    let first = ["text", "function_call", "function_result"];
    let second = ["function_call", "computer_tool_call"];
    assert_eq!(
        kept("model", &session).await,
        [&first[..], &second].concat()
    );
    let all = [&first[..], &second, &["function_result"]].concat();
    assert_eq!(kept("audit", &session).await, all);
}
