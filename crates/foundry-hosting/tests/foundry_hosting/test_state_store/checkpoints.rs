//! Checkpoints of workflows in the state store.

use std::sync::Arc;

use agent_framework_core::Session;
use agent_framework_core::types::ErrorKind;
use agent_framework_foundry_hosting::{
    CheckpointStores as _, FoundryCheckpoints, FoundrySessions, HttpStateStores, RequestContext,
    SessionStores as _, StateStores,
};
use agent_framework_testkit::{FakeTransport, HttpReply};
use agent_framework_workflows::{CheckpointStorage, WorkflowCheckpoint};
use http::StatusCode;
use serde_json::{Value, json};

use super::sessions::key;
use crate::flows::text_of;
use crate::recorder::Recorder;
use crate::request::{call, context, scope};

const TIME: &str = "2026-01-01T00:00:00+00:00";

fn checkpoint(id: &str, time: &str, previous: Option<&str>) -> WorkflowCheckpoint {
    let json = json!({
        "workflow_name": "workflow", "graph_signature_hash": "hash", "checkpoint_id": id,
        "previous_checkpoint_id": previous, "timestamp": time,
    });
    serde_json::from_value(json).unwrap()
}

fn plain(id: &str) -> WorkflowCheckpoint {
    checkpoint(id, TIME, None)
}

/// The checkpoints of a request on an own machine.
fn local(stores: impl StateStores + 'static) -> Arc<dyn CheckpointStorage> {
    let all = FoundryCheckpoints::new(Arc::new(stores));
    all.for_request(None, "context-1", &call("call-1")).unwrap()
}

/// The checkpoints of a request in the service.
fn hosted(stores: &Recorder, id: &str, request: &RequestContext) -> Arc<dyn CheckpointStorage> {
    let all = FoundryCheckpoints::new(Arc::new(stores.clone()));
    all.for_request(Some(&scope(request)), id, request).unwrap()
}

async fn latest(checkpoints: &[WorkflowCheckpoint]) -> Option<String> {
    let store = local(Recorder::default());
    for one in checkpoints {
        store.save(one).await.unwrap();
    }
    let latest = store.latest("workflow").await.unwrap();
    latest.map(|one| one.checkpoint_id)
}

#[tokio::test]
async fn test_save_uses_context_scoped_store() {
    let stores = Recorder::default();
    let id = local(stores.clone()).save(&plain("checkpoint-1")).await;
    assert_eq!(id.unwrap(), "checkpoint-1");
    assert_eq!(
        stores.log(),
        [
            "open checkpoints/context-1 by call-1",
            "set checkpoint-1 by call-1"
        ]
    );
}

#[tokio::test]
async fn test_load_returns_checkpoint() {
    let stores = Recorder::default();
    let store = local(stores.clone());
    store.save(&plain("checkpoint-1")).await.unwrap();
    let found = store.load("checkpoint-1").await.unwrap();
    assert_eq!(
        serde_json::to_value(found).unwrap(),
        serde_json::to_value(plain("checkpoint-1")).unwrap()
    );
    let last = stores.log().pop();
    assert_eq!(last.unwrap(), "get checkpoint-1 by call-1");
}

#[tokio::test]
async fn test_load_raises_for_missing_checkpoint() {
    let store = local(Recorder::default());
    let error = store.load("missing").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
    let text = "No checkpoint found with ID missing";
    assert!(error.to_string().contains(text));
}

#[tokio::test]
async fn test_list_checkpoints_paginates_and_filters_by_workflow() {
    let page = |keys: &[&str], last: Option<&str>| {
        let data: Vec<Value> = keys.iter().map(|key| json!({"key": key})).collect();
        let page = json!({"data": data, "last_id": last, "has_more": last.is_some()});
        HttpReply::json(&page)
    };
    let item = |one: &WorkflowCheckpoint| HttpReply::json(&json!({"value": one, "etag": "1"}));
    let mut other = plain("checkpoint-2");
    other.workflow_name = "other".to_owned();
    let gone = HttpReply::status(StatusCode::NOT_FOUND, "");
    let service = FakeTransport::new()
        .reply(HttpReply::json(&json!({"name": "checkpoints"})))
        .reply(page(&["checkpoint-1"], Some("cursor-1")))
        .reply(item(&plain("checkpoint-1")))
        .reply(page(&["deleted", "checkpoint-2"], None))
        .reply(gone)
        .reply(item(&other));
    let store = local(HttpStateStores::new(Arc::new(service.clone())));
    assert_eq!(store.list_ids("workflow").await.unwrap(), ["checkpoint-1"]);
    let sent = service.sent();
    assert_eq!(sent.len(), 6);
    assert!(sent[3].path.contains("cursor-1"));
}

#[tokio::test]
async fn test_delete_reports_whether_checkpoint_existed() {
    let store = local(Recorder::default());
    store.save(&plain("checkpoint-1")).await.unwrap();
    assert!(store.delete("checkpoint-1").await.unwrap());
    assert!(!store.delete("checkpoint-1").await.unwrap());
}

#[tokio::test]
async fn test_get_latest_uses_timestamp_and_list_ids_filters() {
    let store = local(Recorder::default());
    let newer = checkpoint("newer", "2026-01-02T00:00:00+00:00", None);
    store.save(&newer).await.unwrap();
    store.save(&plain("older")).await.unwrap();
    let latest = store.latest("workflow").await.unwrap().unwrap();
    assert_eq!(latest.checkpoint_id, "newer");
    let mut ids = store.list_ids("workflow").await.unwrap();
    ids.sort();
    assert_eq!(ids, ["newer", "older"]);
}

#[tokio::test]
async fn test_get_latest_resolves_timestamp_ties_through_lineage() {
    let time = "2026-01-02T00:00:00+00:00";
    let all = [
        plain("older"),
        checkpoint("parent", time, Some("older")),
        checkpoint("child", time, Some("parent")),
        checkpoint("grandchild", time, Some("child")),
    ];
    for order in [[1, 2, 3], [3, 2, 1], [2, 3, 1]] {
        let mut listed = vec![all[0].clone()];
        listed.extend(order.map(|index| all[index].clone()));
        assert_eq!(latest(&listed).await.unwrap(), "grandchild");
    }
}

#[tokio::test]
async fn test_get_latest_breaks_ties_between_unsuperseded_checkpoints_by_id() {
    let leaf = |id| checkpoint(id, "2026-01-02T00:00:00+00:00", Some("older"));
    for ids in [["leaf-a", "leaf-b"], ["leaf-b", "leaf-a"]] {
        let listed = [plain("older"), leaf(ids[0]), leaf(ids[1])];
        assert_eq!(latest(&listed).await.unwrap(), "leaf-b");
    }
}

#[tokio::test]
async fn test_get_latest_accepts_mixed_naive_and_aware_timestamps_after_save() {
    for (parent, child, expected) in [
        ("2026-01-01T00:00:00", "2026-01-02T00:00:00+00:00", "child"),
        ("2026-01-01T00:00:00+00:00", "2026-01-02T00:00:00", "child"),
        ("2026-01-01T00:00:00", "2026-01-01T00:00:00+00:00", "child"),
        ("2026-01-01T00:00:00", "2026-01-01T01:00:00+01:00", "child"),
        ("2026-01-02T01:00:00+02:00", "2026-01-02T00:00:00", "child"),
        ("2026-01-02T00:00:00", "2026-01-01T00:00:00+00:00", "parent"),
    ] {
        let mut both = [
            checkpoint("parent", parent, None),
            checkpoint("child", child, Some("parent")),
        ];
        assert_eq!(latest(&both).await.unwrap(), expected);
        both.reverse();
        assert_eq!(latest(&both).await.unwrap(), expected);
    }
}

#[tokio::test]
async fn test_get_latest_returns_none_when_no_checkpoints_exist() {
    assert_eq!(latest(&[]).await, None);
}

#[tokio::test]
async fn test_checkpoint_storage_provider_creates_request_scoped_storage() {
    let stores = Recorder::default();
    for id in ["call-1", "call-2"] {
        let store = hosted(&stores, "context-1", &call(id));
        store.save(&plain("checkpoint-1")).await.unwrap();
    }
    let log = stores.log();
    assert_eq!(log.len(), 4);
    assert!(log[..2].iter().all(|line| line.ends_with(" by call-1")));
    assert!(log[2..].iter().all(|line| line.ends_with(" by call-2")));
}

#[test]
fn test_checkpoint_stores_require_context_id() {
    let request = call("call-1");
    let all = FoundryCheckpoints::new(Arc::new(Recorder::default()));
    for scope in [None, Some(&scope(&request))] {
        let text = text_of(all.for_request(scope, "", &request));
        assert!(text.contains("context_id must be provided"));
    }
}

#[tokio::test]
async fn test_hosted_store_names_partition_sandbox_and_forward_call_id() {
    let stores = Recorder::default();
    for (call, sandbox) in [
        ("call-1", "../sandbox/".repeat(100)),
        ("call-2", "other-sandbox".to_owned()),
    ] {
        let request = context(Some(call), Some("user-1"), &sandbox);
        let sessions = FoundrySessions::new(Arc::new(stores.clone()));
        let sessions = sessions.for_request(Some(&scope(&request)), &request);
        let saved = sessions.save(&key("response-1"), &Session::new()).await;
        saved.unwrap();
        let checkpoints = hosted(&stores, "../../conversation", &request);
        checkpoints.save(&plain("checkpoint-1")).await.unwrap();
    }
    let log = stores.log();
    let open: Vec<&str> = log
        .iter()
        .filter_map(|line| line.strip_prefix("open "))
        .collect();
    assert_eq!(open.len(), 4);
    let mut names: Vec<&str> = open
        .iter()
        .filter_map(|line| line.split_once(" by "))
        .map(|(name, _)| name)
        .collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), 4);
    for name in names {
        assert_eq!(name.split('/').nth(1), Some("v2"));
        assert!(name.len() <= 128);
        for private in ["user-1", "sandbox", "conversation"] {
            assert!(!name.contains(private));
        }
    }
    for call in ["call-1", "call-2"] {
        let of = |line: &&String| line.ends_with(&format!(" by {call}"));
        assert_eq!(log.iter().filter(of).count(), log.len() / 2);
    }
}

#[tokio::test]
async fn test_hosted_scope_does_not_read_existing_unscoped_checkpoint() {
    let (stores, request) = (Recorder::default(), call("call-1"));
    let legacy = FoundryCheckpoints::new(Arc::new(stores.clone()));
    let legacy = legacy.for_request(None, "conversation-1", &request);
    let legacy = legacy.unwrap();
    legacy.save(&plain("checkpoint-1")).await.unwrap();
    let scoped = hosted(&stores, "conversation-1", &request);
    let missing = scoped.load("checkpoint-1").await;
    assert!(text_of(missing).contains("No checkpoint found"));
}

#[tokio::test]
async fn test_hosted_session_and_checkpoint_data_stay_in_one_sandbox() {
    let stores = Recorder::default();
    let first = context(Some("call-1"), Some("user-1"), "sandbox-1");
    let continued = context(Some("call-2"), Some("user-1"), "sandbox-1");
    let second = context(Some("call-1"), Some("user-1"), "sandbox-2");
    let sessions = |request: &RequestContext| {
        let all = FoundrySessions::new(Arc::new(stores.clone()));
        all.for_request(Some(&scope(request)), request)
    };
    let id = key("response-1");
    sessions(&first).save(&id, &Session::new()).await.unwrap();
    assert!(sessions(&second).load(&id).await.unwrap().is_none());
    assert!(sessions(&continued).load(&id).await.unwrap().is_some());

    let checkpoints = |request| hosted(&stores, "conversation-1", request);
    let saved = checkpoints(&first).save(&plain("checkpoint-1")).await;
    saved.unwrap();
    checkpoints(&continued).load("checkpoint-1").await.unwrap();
    let foreign = checkpoints(&second).load("checkpoint-1").await;
    assert!(text_of(foreign).contains("No checkpoint found"));
}
