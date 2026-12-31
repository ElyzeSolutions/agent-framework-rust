//! Calls that waited for others, when the reader leaves the run that starts them.

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{Session, Tool, keys};
use agent_framework_testkit::{
    FakeClient, Reply, TestAgent, answer, broken_pair, in_time, saved_history, say, tool, update,
};
use futures_util::StreamExt as _;
use serde_json::json;

#[tokio::test]
async fn get_streaming_response_async_enumeration_abandoned_early_does_not_restore_pending_calls_async()
 {
    let backend = tool("backend", &[], |_| "from the backend".to_owned());
    let host = Tool::declaration("frontend", "", json!({"type": "object"}));
    let batch = vec![
        Content::function_call("call1", "backend", "{}"),
        Content::function_call("call2", "frontend", "{}"),
    ];
    let first = update(vec![Content::text("first")]);
    let client = FakeClient::new([
        Reply::from(answer(batch)),
        Reply::Silent(vec![first]),
        Reply::from(say("done")),
    ]);
    let agent = TestAgent::with_history(&client, &[backend.clone(), host]);
    let session = Session::new();
    let paused = agent.run(&session, ["go"], true).await;
    paused.end.unwrap();
    assert_eq!(backend.call_count(), 0);

    let result = Message::new(Role::TOOL, vec![Content::function_result("call2", "shown")]);
    let mut stream = agent.open(&session, vec![result.clone()]).await.unwrap();
    in_time(async {
        while client.calls() < 2 {
            stream.next().await.unwrap().unwrap();
        }
    })
    .await;
    drop(stream);
    assert_eq!(backend.call_count(), 1);
    let approvals = session.get::<serde_json::Value>(keys::APPROVALS).unwrap();
    let is_waiting =
        approvals.is_some_and(|record| record.get("pending_mixed_pause_batch").is_some());
    assert!(!is_waiting);

    let again = agent.run(&session, [result], true).await;
    assert_eq!(again.response().text(), "done");
    assert_eq!(backend.call_count(), 1);
    assert_eq!(broken_pair(&saved_history(&session)), None);
}
