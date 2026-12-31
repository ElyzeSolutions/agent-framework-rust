//! When a run saves the conversation.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{
    AgUiAgent, AgUiOptions, ApprovalStore, ConversationKeeper, MemorySnapshots, RequestFacts,
};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_testkit::in_time;
use tokio::sync::Notify;

use crate::support::*;

fn lost() -> Result<()> {
    Err(Error::new(
        ErrorKind::ChatClientInvalidResponse,
        "provider invalidated partial response output",
    ))
}

fn scoped() -> RequestFacts {
    RequestFacts::scoped("tenant-a")
}

fn start(thread: &str) -> Value {
    in_run(thread, "run", &user("Start")["messages"])
}

fn with_store(store: &SeenStore) -> AgUiOptions {
    AgUiOptions::new().snapshots(store.clone())
}

fn plain_store() -> SeenStore {
    SeenStore::new(|_| {})
}

#[tokio::test]
async fn test_finish_reason_and_trailing_usage_do_not_persist_invalidated_model_output() {
    let agent = Acting::new(|_, out| async move {
        let lookup = json!([call("lookup", "c1", json!({}))]);
        out.send(agent_update(
            &json!({"contents": lookup, "role": "assistant", "finish_reason": "tool_calls"}),
        ))
        .await;
        let usage = json!([{"type": "usage", "usage_details": {"input_token_count": 1}}]);
        out.send(agent_update(
            &json!({"contents": usage, "role": "assistant"}),
        ))
        .await;
        lost()
    });
    let store = plain_store();
    let before = json!([{"id": "baseline", "role": "user", "content": "Persisted baseline"}]);
    keep(
        &store,
        "tenant-a",
        "invalidated-thread",
        &json!({"messages": before}),
    )
    .await;
    let agent = AgUiAgent::with_options(agent, with_store(&store));
    let (_, error) = try_play(&agent, &start("invalidated-thread"), scoped()).await;

    raises::<(), _>(Err(error.unwrap()), "provider invalidated");
    let kept = kept(&store, "tenant-a", "invalidated-thread").await;
    assert_eq!(kept["messages"], before);
}

#[tokio::test]
async fn test_tool_result_safe_point_excludes_unfinalized_sibling_output() {
    let agent = Acting::new(|_, out| async move {
        let lookup = json!([call("lookup", "safe-call", json!({}))]);
        out.send(agent_update(
            &json!({"contents": lookup, "role": "assistant", "finish_reason": "tool_calls"}),
        ))
        .await;
        let contents = json!([
            {"type": "text", "text": "unfinalized sibling text"},
            {"type": "text_reasoning", "id": "unsafe-reasoning", "text": "unfinalized reasoning"},
            function_result("safe-call", "completed tool output"),
        ]);
        out.send(agent_update(&json!({"contents": contents, "role": "tool"})))
            .await;
        lost()
    });
    let store = plain_store();
    let agent = AgUiAgent::with_options(agent, with_store(&store));
    let (_, error) = try_play(&agent, &start("safe-projection-thread"), scoped()).await;

    raises::<(), _>(Err(error.unwrap()), "provider invalidated");
    let kept = kept(&store, "tenant-a", "safe-projection-thread").await;
    let messages = kept["messages"].to_string();
    assert!(messages.contains("safe-call"));
    assert!(messages.contains("completed tool output"));
    assert!(!messages.contains("unfinalized sibling text"));
    assert!(!messages.contains("unfinalized reasoning"));
}

/// Runs a call and its result, and stops there until the store has the result. Gives the messages of that moment and of the end.
async fn saved_after_result(called: Value, result: Value, output: &'static str) -> [String; 2] {
    let (saved, go_on) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let wait = Arc::clone(&go_on);
    let agent = Acting::new(move |_, out| {
        let (called, result, wait) = (called.clone(), result.clone(), Arc::clone(&wait));
        async move {
            out.send(agent_update(
                &json!({"contents": [called], "role": "assistant", "finish_reason": "tool_calls"}),
            ))
            .await;
            out.send(agent_update(&json!({"contents": [result], "role": "tool"})))
                .await;
            wait.notified().await;
            let done = json!([{"type": "text", "text": "done"}]);
            out.send(agent_update(
                &json!({"contents": done, "role": "assistant", "finish_reason": "stop"}),
            ))
            .await;
            Ok(())
        }
    });
    let is_saved = Arc::clone(&saved);
    let store = SeenStore::new(move |snapshot| {
        if as_json(&snapshot.messages).to_string().contains(output) {
            is_saved.notify_one();
        }
    });
    let agent = AgUiAgent::with_options(agent, with_store(&store));
    let run =
        tokio::spawn(
            async move { play_as(&agent, &start("tool-safe-point-thread"), scoped()).await },
        );
    in_time(saved.notified()).await;
    let messages = || async {
        let kept = kept(&store, "tenant-a", "tool-safe-point-thread").await;
        kept["messages"].to_string()
    };
    let before = messages().await;
    go_on.notify_one();
    in_time(run).await.unwrap();
    [before, messages().await]
}

#[tokio::test]
async fn test_snapshot_is_saved_after_tool_result_without_finish_reason() {
    let called = call("lookup", "call-1", json!({}));
    let result = function_result("call-1", "tool-output");
    let [before, after] = saved_after_result(called, result, "tool-output").await;

    assert!(before.contains("tool-output") && !before.contains("done"));
    assert!(after.contains("tool-output") && after.contains("done"));
}

#[tokio::test]
async fn test_snapshot_is_saved_after_mcp_tool_result_without_finish_reason() {
    let called = json!({
        "type": "mcp_server_tool_call",
        "call_id": "mcp-1",
        "tool_name": "lookup",
        "server_name": "server",
        "arguments": {},
    });
    let result = mcp_result("mcp-1", "mcp-output");
    let [before, _] = saved_after_result(called, result, "mcp-output").await;

    assert!(before.contains("mcp-output") && !before.contains("done"));
}

#[tokio::test]
async fn test_service_session_snapshot_waits_for_terminal_continuation_state() {
    let agent = Acting::new(|request, out| async move {
        let round = |text: &str| {
            let contents = json!([{"type": "text", "text": text}]);
            agent_update(
                &json!({"contents": contents, "role": "assistant", "finish_reason": "stop"}),
            )
        };
        out.send(round("round-one")).await;
        let session = request.session.unwrap();
        session.set_service_id(Some("provider-continuation".into()));
        out.send(round("-round-two")).await;
        Ok(())
    });
    let store = plain_store();
    let agent = AgUiAgent::with_options(
        agent,
        with_store(&store).conversation(ConversationKeeper::Service),
    );
    play_as(&agent, &start("service-safe-point-thread"), scoped()).await;

    assert_eq!(store.saves(), 1);
    let kept = kept(&store, "tenant-a", "service-safe-point-thread").await;
    assert!(kept["messages"].to_string().contains("round-one-round-two"));
    assert_eq!(
        kept["session_state"],
        json!({"__ag_ui_provider_service_session_id": "provider-continuation"})
    );
}

/// An agent that asks one question, after these contents.
fn asking(id: &str, call_id: &str, before: &Value) -> Stub {
    let mut called = call("write_doc", call_id, json!({"content": "draft"}));
    called["id"] = id.into();
    let question = json!({"type": "function_approval_request", "id": id, "function_call": called});
    let contents = chain(&[before.clone(), json!([question])]);
    Stub::new(&json!([{"contents": contents, "role": "assistant", "finish_reason": "tool_calls"}]))
}

#[tokio::test]
async fn test_interrupt_snapshot_is_saved_after_approval_lifecycle_registration() {
    let stub = asking(
        "approval-occurrence",
        "provider-call",
        &json!([
            {"type": "text", "text": "unfinalized approval sibling"},
            {"type": "text_reasoning", "id": "approval-reasoning", "text": "unfinalized approval reasoning"},
        ]),
    );
    let approvals = Arc::new(ApprovalStore::new());
    let known = Arc::clone(&approvals);
    let saved = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&saved);
    let store = SeenStore::new(move |snapshot| {
        for question in snapshot.interrupt.iter().flatten() {
            let id = question["id"].as_str().unwrap();
            assert!(known.find(&at("tenant-a/approval-thread"), id).is_some());
        }
        log.lock()
            .unwrap()
            .push(as_json(&snapshot.messages).to_string());
    });
    let agent = AgUiAgent::with_approvals(Arc::new(stub), with_store(&store), approvals);
    play_as(&agent, &start("approval-thread"), scoped()).await;

    let kept = kept(&store, "tenant-a", "approval-thread").await;
    assert_eq!(kept["interrupt"][0]["id"], "approval-occurrence");
    let saved = saved.lock().unwrap().clone();
    assert!(saved.len() >= 2);
    for part in [
        "unfinalized approval sibling",
        "unfinalized approval reasoning",
    ] {
        assert!(!saved[0].contains(part));
        assert!(kept["messages"].to_string().contains(part));
    }
}

#[tokio::test]
async fn test_plain_async_iterable_persists_waiting_approval_snapshot() {
    let store = Arc::new(MemorySnapshots::new());
    let options = AgUiOptions::new().snapshots(Arc::<MemorySnapshots>::clone(&store));
    let agent =
        AgUiAgent::with_options(asking("plain-approval", "plain-call", &json!([])), options);
    play_as(&agent, &start("plain-approval-thread"), scoped()).await;

    let kept = kept(&*store, "tenant-a", "plain-approval-thread").await;
    assert_eq!(kept["interrupt"][0]["id"], "plain-approval");
}

#[tokio::test]
async fn test_service_session_approval_snapshot_is_terminal_only() {
    let store = plain_store();
    let options = with_store(&store).conversation(ConversationKeeper::ServiceThread);
    let agent = AgUiAgent::with_options(
        asking("service-approval", "service-call", &json!([])),
        options,
    );
    play_as(&agent, &start("service-approval-thread"), scoped()).await;

    assert_eq!(store.saves(), 1);
}
