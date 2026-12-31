//! A model service that uses the id of a call more than once.

use std::sync::Arc;

use agent_framework_ag_ui::{AgUiOptions, ApprovalStatus, MemorySnapshots};

use super::*;

const SHARED: &str = "provider-shared";

/// `_build_reused_provider_call_id_endpoint`: one call waits, and two free ones have the same id.
fn reused() -> (AgUiAgent, Ran, Arc<MemorySnapshots>) {
    let ran = Ran::new();
    let tools = vec![
        ran.guarded("guarded", &[], "guarded result"),
        ran.free("first-safe", &[], "first safe result"),
        ran.free("second-safe", &[], "second safe result"),
    ];
    let three = ["guarded", "first-safe", "second-safe"]
        .map(|name| call_with_id(&format!("{name}-occurrence"), name, SHARED, "{}"));
    let client = FakeClient::new([reply(&[json!(three)]), says("Done.")]);
    let store = Arc::new(MemorySnapshots::new());
    let options = AgUiOptions::new().shared_snapshots(Arc::<MemorySnapshots>::clone(&store));
    (screen_with(&client, tools, options), ran, store)
}

fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names
}

const RESULTS: [&str; 3] = ["guarded result", "first safe result", "second safe result"];

#[tokio::test]
async fn test_endpoint_agent_approval_resume_distinguishes_hidden_siblings_with_reused_call_id() {
    let (agent, ran, _) = reused();
    let thread = "thread-shared-provider-call";
    let talk = Talk::scoped(agent.clone(), thread);
    let questions = talk.ask("Run all three tools").await;
    assert_eq!(each(&questions, "id"), json!(["guarded-occurrence"]));
    assert_eq!(each(&questions, "toolCallId"), json!([SHARED]));
    assert_eq!(ran.all(), [""; 0]);

    let events = talk.resume(&[agree("guarded-occurrence")]).await;
    no_error(&events);
    assert_eq!(sorted(ran.all()), ["first-safe", "guarded", "second-safe"]);
    let results = results_in(&events);
    assert_eq!(len(&results), 3);
    assert_eq!(set(&each_at(&results, 0)), set(&json!([SHARED])));
    assert_eq!(set(&each_at(&results, 1)), set(&json!(RESULTS)));

    // The free calls are parts of the one question here, not approvals of their own.
    let place = at(&format!("tenant-a/{thread}"));
    let known = agent.approvals().of_thread(&place);
    assert_eq!(known.len(), 1);
    assert_eq!(known[0].question.interrupt_id, "guarded-occurrence");
    assert_eq!(known[0].question.call_id, SHARED);
    let of = |name: &str| json!(format!("{name}-occurrence"));
    let siblings = json!(known[0].question.siblings);
    let ids: Value = items(&siblings)
        .map(|sibling| sibling["function_call"]["id"].clone())
        .collect();
    assert_eq!(ids, json!([of("first-safe"), of("second-safe")]));
    assert_eq!(known[0].status, ApprovalStatus::Settled);
    no_error(&talk.resume(&[agree("guarded-occurrence")]).await);
    assert_eq!(ran.all().len(), 3);
}

#[tokio::test]
async fn test_endpoint_approval_snapshot_keeps_every_result_for_reused_call_id() {
    let (agent, ran, store) = reused();
    let thread = "thread-shared-provider-call-snapshot";
    let talk = Talk::scoped(agent, thread);
    talk.ask("Run all three tools").await;
    let events = talk.resume(&[agree("guarded-occurrence")]).await;
    no_error(&events);
    assert_eq!(sorted(ran.all()), ["first-safe", "guarded", "second-safe"]);

    let results = |messages: &Value| -> Value {
        let results = items(messages).filter(|message| message["role"] == "tool");
        let result = |message: &Value| {
            let id = message.get("toolCallId").or(message.get("tool_call_id"));
            json!([id, message["content"]])
        };
        results.map(result).collect()
    };
    let expected: Value = RESULTS
        .iter()
        .map(|result| json!([SHARED, result]))
        .collect();
    let messages = messages_in(&events);
    assert_eq!(results(&messages), expected);
    assert_eq!(
        each(&messages, "role"),
        json!(["user", "assistant", "tool", "tool", "tool", "assistant"])
    );
    let saved = kept(&*store, "tenant-a", thread).await;
    assert_eq!(results(&saved["messages"]), expected);
}

#[tokio::test]
async fn test_endpoint_agent_approval_batch_keeps_distinct_occurrences_for_reused_call_id() {
    let ran = Ran::new();
    let tools = vec![
        ran.free("first_tool", &[], "first result"),
        ran.free("second_tool", &[], "second result"),
    ];
    let agent = screen(&FakeClient::new([says("Done.")]), tools);
    let thread = "thread-shared-call";
    let ids = [
        ("approval-first", "first_tool"),
        ("approval-second", "second_tool"),
    ]
    .map(|(id, tool)| asked(&agent, thread, (id, "call-shared", tool, "{}")));
    let talk = Talk::new(agent.clone(), thread);
    let answers = [agree("approval-first"), agree("approval-second")];
    let events = talk.resume(&answers).await;
    no_error(&events);
    for id in ids {
        assert_eq!(status(agent.approvals(), id), ApprovalStatus::Settled);
    }
    assert_eq!(ran.all(), ["first_tool", "second_tool"]);
    let results = each_at(&results_in(&events), 1);
    assert_eq!(results, json!(["first result", "second result"]));
}
