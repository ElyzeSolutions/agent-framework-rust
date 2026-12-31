//! Python: `core/tests/workflow/test_request_info_event_rehydrate.py`.

use std::time::SystemTime;

use agent_framework_core::types::Content;
use agent_framework_workflows::{
    CheckpointStorage as _, Context, DataType, DataValue, Executor, InMemoryCheckpointStorage,
    Memory, RequestInfo, RunState, WorkflowBuilder, WorkflowCheckpoint, WorkflowData,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::helpers::{TempFolder, named, read, shared, states};
use crate::test_request_info_and_response::{
    Calculation, UserApproval, approval_executor, find, multi_executor,
};
use crate::test_workflow::only;

fn request(id: &str, data: DataValue, response_type: DataType) -> RequestInfo {
    RequestInfo {
        request_id: id.into(),
        source_executor_id: "review_gateway".into(),
        data,
        response_type,
    }
}

/// A request goes through its text and comes back the same.
fn comes_back(data: DataValue, response_type: DataType) -> RequestInfo {
    let before = request("request-123", data, response_type);
    let text = serde_json::to_string(&before).unwrap();
    let after: RequestInfo = serde_json::from_str(&text).unwrap();
    assert_eq!(after, before);
    after
}

#[test]
fn test_workflow_event_from_dict_roundtrips_none_type() {
    comes_back(DataValue::new(1_i64), i64::data_type());
    let nothing = comes_back(DataValue::json(Value::Null), String::data_type());
    assert_eq!(nothing.data.get::<Value>(), Some(Value::Null));
    comes_back(
        DataValue::new("payload".to_owned()),
        DataType::named("null"),
    );
}

#[test]
fn test_workflow_event_from_dict_preserves_generic_response_type() {
    let question = DataValue::new("Attach the file.".to_owned());
    let after = comes_back(question, Vec::<Content>::data_type());
    assert_eq!(after.response_type, DataType::list(Content::data_type()));
}

#[test]
fn test_workflow_event_preserves_other_generic_serialization() {
    // Python keeps only the outer type of these. Here nothing is lost.
    for kind in [
        Vec::<i64>::data_type(),
        DataType::list(DataType::OneOf(vec![
            String::data_type(),
            DataType::named("null"),
        ])),
        Vec::<std::collections::BTreeMap<String, Vec<i64>>>::data_type(),
    ] {
        comes_back(DataValue::new("Question".to_owned()), kind);
    }
}

#[test]
fn test_workflow_event_from_dict_accepts_explicit_allowed_types() {
    let json = json!({
        "type": "request_info", "request_id": "request-123", "source_executor_id": "review_gateway",
        "data": { "type": "user_approval_request", "value": { "prompt": "Approve?", "context": "" } },
        "response_type": "explicit_response",
    });
    let request: RequestInfo = serde_json::from_value(json).unwrap();
    assert_eq!(
        request.data.get::<UserApproval>().unwrap().prompt,
        "Approve?"
    );
    assert_eq!(request.response_type, DataType::named("explicit_response"));
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Timed {
    issued_at: SystemTime,
}

impl WorkflowData for Timed {
    fn data_type() -> DataType {
        DataType::named("timed_approval")
    }
}

/// A checkpoint of this workflow with these requests, as text.
fn waiting(signature: &str, requests: impl IntoIterator<Item = RequestInfo>) -> String {
    let mut one = WorkflowCheckpoint::new("test_name", signature);
    for request in requests {
        let id = request.request_id.clone();
        one.pending_request_info_events.insert(id, request);
    }
    serde_json::to_string(&one).unwrap()
}

/// The requests that a workflow shows after it took this checkpoint.
async fn restored(text: &str, workflow: &agent_framework_workflows::Workflow) -> Vec<RequestInfo> {
    let storage = std::sync::Arc::new(InMemoryCheckpointStorage::new());
    let id = storage.save(&serde_json::from_str(text).unwrap()).await;
    let run = workflow.resume().checkpoint(id.unwrap()).storage(storage);
    let result = run.await.unwrap();
    result.requests().into_iter().cloned().collect()
}

#[tokio::test]
async fn test_rehydrate_request_info_event() {
    let workflow = only(&approval_executor(&Memory::default()));
    let question = UserApproval {
        prompt: "Approve?".into(),
        context: String::new(),
    };
    let request = request(
        "request-123",
        DataValue::new(question.clone()),
        bool::data_type(),
    );
    let text = waiting(workflow.signature_hash(), [request.clone()]);
    let after = restored(&text, &workflow).await;
    assert_eq!(after, [request]);
    assert_eq!(after[0].data.get::<UserApproval>(), Some(question));
}

#[tokio::test]
async fn test_request_info_event_serializes_non_json_payloads() {
    let workflow = only(&approval_executor(&Memory::default()));
    let issued_at = crate::test_checkpoint::values::time();
    let timed = request(
        "req-1",
        DataValue::new(Timed { issued_at }),
        bool::data_type(),
    );
    let text = waiting(workflow.signature_hash(), [timed]);
    let after = restored(&text, &workflow).await;
    assert_eq!(after[0].data.get::<Timed>(), Some(Timed { issued_at }));
}

#[tokio::test]
async fn test_checkpoint_with_pending_request_info_events() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let result = Memory::default();
    let build = |executor: Executor| {
        let build = WorkflowBuilder::new(executor).checkpoints(shared(&storage));
        build.build().unwrap()
    };
    let first = build(approval_executor(&Memory::default()));
    let asked = first
        .run("checkpoint test operation".to_owned())
        .await
        .unwrap();
    let (id, question) = find::<UserApproval>(&asked.requests());
    let saved = storage.latest(first.name()).await.unwrap().unwrap();
    let request = &saved.pending_request_info_events[id];
    assert_eq!(request.source_executor_id, "approval_executor");
    assert_eq!(request.data.get::<UserApproval>(), Some(question.clone()));

    // Another process goes on, first only to see the request.
    let second = build(approval_executor(&result));
    let shown = second
        .resume()
        .checkpoint(saved.checkpoint_id)
        .await
        .unwrap();
    let state = shown.final_state();
    assert_eq!(state, Some(RunState::IdleWithPendingRequests));
    assert_eq!(find::<UserApproval>(&shown.requests()), (id, question));
    let done = second.resume().answer(id, true).await.unwrap();
    assert_eq!(done.final_state(), Some(RunState::Idle));
    let wanted = "Operation approved: Please approve the operation: checkpoint test operation";
    assert_eq!(result.get(), wanted);
}

#[tokio::test]
async fn test_checkpoint_restore_with_responses_does_not_reemit_handled_requests() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let first = only(&approval_executor(&Memory::default()));
    let run = first.run("test".to_owned()).storage(shared(&storage));
    let asked = run.await.unwrap();
    let id = &asked.requests()[0].request_id;

    let result = Memory::default();
    let second = only(&approval_executor(&result));
    let run = second
        .resume()
        .checkpoint(first.last_checkpoint_id().unwrap());
    let run = run.storage(storage).answer(id, true);
    let (events, error) = read(run.stream()).await;
    assert!(error.is_none());
    assert_eq!(named(&events, "request_info").len(), 0);
    assert!(result.get().starts_with("Operation approved"));
}

#[tokio::test]
async fn test_checkpoint_restore_with_partial_responses_reemits_unhandled_requests() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let first = only(&multi_executor(&Memory::default()));
    let run = first
        .run("start batch".to_owned())
        .storage(shared(&storage));
    let asked = run.await.unwrap();
    let (approval, _) = find::<UserApproval>(&asked.requests());
    let (calculation, _) = find::<Calculation>(&asked.requests());

    let second = only(&multi_executor(&Memory::default()));
    let run = second
        .resume()
        .checkpoint(first.last_checkpoint_id().unwrap());
    let run = run.storage(storage).answer(approval, true);
    let (events, _) = read(run.stream()).await;
    let shown = named(&events, "request_info");
    let [agent_framework_workflows::WorkflowEvent::Request(request)] = shown[..] else {
        panic!("one request must be open: {shown:?}");
    };
    assert_eq!(request.request_id, calculation);
    let last = states(&events).last().copied();
    assert_eq!(last, Some(RunState::IdleWithPendingRequests));
}

#[tokio::test]
async fn test_apply_checkpoint_drops_stale_events() {
    let workflow = only(&approval_executor(&Memory::default()));
    let stale = workflow.run("stale".to_owned()).await.unwrap();
    assert_eq!(stale.requests().len(), 1);
    let question = DataValue::new("keep".to_owned());
    let text = waiting(
        workflow.signature_hash(),
        [request("keep-me", question, bool::data_type())],
    );
    let after = restored(&text, &workflow).await;
    let ids: Vec<&str> = after.iter().map(|one| &*one.request_id).collect();
    assert_eq!(ids, ["keep-me"]);
    let old = &stale.requests()[0].request_id;
    let error = workflow.resume().answer(old, true).await.unwrap_err();
    assert!(error.message().contains("unknown request ID"), "{error}");
}

#[tokio::test]
async fn test_apply_checkpoint_preserves_streaming_flag() {
    let shows = Executor::function("shows", |_: String, ctx: Context<(), bool>| async move {
        ctx.output(ctx.is_streaming());
        Ok(())
    });
    let workflow = only(&shows.unwrap());
    let storage = std::sync::Arc::new(InMemoryCheckpointStorage::new());
    let run = workflow.run("go".to_owned()).storage(shared(&storage));
    run.await.unwrap();
    let mut all = storage.list(workflow.name()).await.unwrap();
    all.sort_by_key(|one| one.iteration_count);
    let run = workflow.resume().checkpoint(&all[0].checkpoint_id);
    let (events, _) = read(run.storage(storage).stream()).await;
    let outputs = named(&events, "output");
    assert_eq!(outputs[0].output::<bool>(), Some(true));
}
