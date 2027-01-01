//! `azure-cosmos/tests/test_cosmos_checkpoint_storage.py`

mod closing;
mod get_latest;
mod init;

use agent_framework_core::types::ErrorKind;
use agent_framework_cosmos::{
    CosmosCheckpointStorage, CosmosCheckpointStorageBuilder, Environment,
};
use agent_framework_workflows::{
    CheckpointStorage, DataType, DataValue, WorkflowCheckpoint, WorkflowData, WorkflowMessage,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::account::with_container;
use crate::support::logs::logs_of;
use crate::support::{Fake, Seen, Trouble};

const TABLE: &str = "checkpoints";
const WORKFLOW: &str = "test-workflow";

/// A storage in a container that exists already.
fn storage(fake: &Fake) -> CosmosCheckpointStorage {
    let container = fake.table(TABLE, &["/workflow_name"]);
    let builder = CosmosCheckpointStorage::builder().in_container(container);
    builder.build().unwrap()
}

/// A storage with a client of the program, which creates what does not exist.
fn with_client(fake: &Fake) -> CosmosCheckpointStorageBuilder {
    CosmosCheckpointStorage::builder()
        .environment(Environment::empty())
        .client(fake.client())
        .database("db1")
        .container(TABLE)
}

fn checkpoint(id: &str) -> WorkflowCheckpoint {
    at(id, None, "2025-01-01T00:00:00+00:00")
}

fn at(id: &str, previous: Option<&str>, timestamp: &str) -> WorkflowCheckpoint {
    let mut one = WorkflowCheckpoint::new(WORKFLOW, "abc123");
    one.checkpoint_id = id.into();
    one.previous_checkpoint_id = previous.map(Into::into);
    one.timestamp = timestamp.into();
    one.state.insert("counter".into(), json!(42));
    one.iteration_count = 1;
    one
}

/// The document as the Python version writes it, with the fields of the service.
fn document(one: &WorkflowCheckpoint) -> Value {
    let mut document = serde_json::to_value(one).unwrap();
    document["id"] = format!("{}_{}", one.workflow_name, one.checkpoint_id).into();
    document["_rid"] = "abc".into();
    document["_self"] = "dbs/abc/colls/def/docs/ghi".into();
    document["_attachments"] = "attachments/".into();
    document["_ts"] = 1_700_000_000.into();
    document
}

fn put(fake: &Fake, all: &[WorkflowCheckpoint]) {
    for one in all {
        fake.put(TABLE, document(one));
    }
}

fn ids(all: &[WorkflowCheckpoint]) -> Vec<&str> {
    all.iter().map(|one| &*one.checkpoint_id).collect()
}

/// JSON has only texts as keys, so this value has no JSON form.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct NoJson(std::collections::BTreeMap<Vec<u8>, u8>);

impl WorkflowData for NoJson {
    fn data_type() -> DataType {
        DataType::named("no_json")
    }
}

// Save.

#[tokio::test]
async fn test_save_upserts_document() {
    let fake = Fake::new();
    let one = checkpoint("cp-1");
    let id = storage(&fake).save(&one).await.unwrap();
    assert_eq!(id, "cp-1");
    let batches = fake.batches();
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].partition(), json!([WORKFLOW]));
    assert_eq!(batches[0].body[0]["operationType"], "Upsert");
    let document = &batches[0].body[0]["resourceBody"];
    assert_eq!(document["id"], "test-workflow_cp-1");
    assert_eq!(document["workflow_name"], WORKFLOW);
    assert_eq!(document["graph_signature_hash"], "abc123");
    assert_eq!(document["state"]["counter"], 42);
}

#[tokio::test]
async fn test_save_returns_checkpoint_id() {
    let one = checkpoint("cp-123");
    let id = storage(&Fake::new()).save(&one).await.unwrap();
    assert_eq!(id, "cp-123");
}

#[tokio::test]
async fn test_save_unencodable_state_raises_checkpoint_exception() {
    let fake = Fake::new();
    let mut one = checkpoint("cp-1");
    let value = NoJson([(vec![1], 1)].into());
    let message = WorkflowMessage::new(DataValue::new(value), "source");
    one.messages.insert("source".into(), vec![message]);
    let error = storage(&fake).save(&one).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
    assert!(error.message().contains("cannot be encoded"), "{error}");
    assert!(fake.seen().is_empty());
}

/// Python refuses a type that is not allowed. Here a value that nobody could read again is refused.
#[tokio::test]
async fn test_save_rejected_checkpoint_does_not_create_database() {
    let fake = Fake::new();
    let storage = with_client(&fake).database("new").build().unwrap();
    let mut one = checkpoint("cp-1");
    let deep = (0..200).fold(json!(1), |inside, _| json!([inside]));
    one.state.insert("deep".into(), deep);
    let error = storage.save(&one).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
    assert!(fake.seen().is_empty());
}

// Load.

#[tokio::test]
async fn test_load_returns_checkpoint() {
    let fake = Fake::new();
    let storage = storage(&fake);
    put(&fake, &[checkpoint("cp-load")]);
    let loaded = storage.load("cp-load").await.unwrap();
    assert_eq!(loaded.checkpoint_id, "cp-load");
    assert_eq!(loaded.workflow_name, WORKFLOW);
    assert_eq!(loaded.graph_signature_hash, "abc123");
    assert_eq!(loaded.state["counter"], 42);
}

#[tokio::test]
async fn test_load_nonexistent_raises() {
    let storage = storage(&Fake::new());
    let error = storage.load("nonexistent-id").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
    assert!(error.message().contains("No checkpoint found"), "{error}");
}

#[tokio::test]
async fn test_load_queries_without_partition_key() {
    let fake = Fake::new();
    storage(&fake).load("cp-id").await.unwrap_err();
    let query = fake.queries().remove(0);
    assert_eq!(query.partition(), Value::Null);
    let parameters = json!([{ "name": "@checkpoint_id", "value": "cp-id" }]);
    assert_eq!(query.body["parameters"], parameters);
}

#[tokio::test]
async fn test_load_multiple_workflows_same_checkpoint_id_raises() {
    let fake = Fake::new();
    let storage = storage(&fake);
    let (mut a, mut b) = (checkpoint("shared-id"), checkpoint("shared-id"));
    a.workflow_name = "workflow-a".into();
    b.workflow_name = "workflow-b".into();
    put(&fake, &[a, b]);
    let error = storage.load("shared-id").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
    let text = error.message();
    assert!(text.contains("Multiple checkpoints found"), "{error}");
}

// List.

#[tokio::test]
async fn test_list_checkpoints_returns_checkpoints_for_workflow() {
    let fake = Fake::new();
    let storage = storage(&fake);
    let second = at("cp-2", None, "2025-01-02T00:00:00+00:00");
    put(&fake, &[second, checkpoint("cp-1")]);
    let all = storage.list(WORKFLOW).await.unwrap();
    assert_eq!(ids(&all), ["cp-1", "cp-2"]);
}

#[tokio::test]
async fn test_list_checkpoints_uses_partition_key() {
    let fake = Fake::new();
    storage(&fake).list("my-workflow").await.unwrap();
    assert_eq!(fake.queries()[0].partition(), json!(["my-workflow"]));
}

#[tokio::test]
async fn test_list_checkpoints_empty_returns_empty() {
    let all = storage(&Fake::new()).list(WORKFLOW).await.unwrap();
    assert!(all.is_empty());
}

/// The log names the checkpoint, and it has no value of its state.
#[test]
fn test_list_checkpoints_skips_malformed_documents() {
    let fake = Fake::new();
    let storage = storage(&fake);
    let bad = json!({ "id": "bad_doc", "workflow_name": WORKFLOW, "not_a_checkpoint": true });
    fake.put(TABLE, bad);
    let mut damaged = document(&checkpoint("cp-damaged"));
    damaged["iteration_count"] = "a private text".into();
    fake.put(TABLE, damaged);
    put(&fake, &[checkpoint("cp-valid")]);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let (all, lines) = logs_of(|| runtime.block_on(storage.list(WORKFLOW)));
    assert_eq!(ids(&all.unwrap()), ["cp-valid"]);
    let lines = lines.join("\n");
    assert!(lines.contains("Failed to decode"), "{lines}");
    assert!(lines.contains("cp-damaged"), "{lines}");
    assert!(!lines.contains("private"), "{lines}");
}

// Delete.

#[tokio::test]
async fn test_delete_existing_returns_true() {
    let fake = Fake::new();
    let storage = storage(&fake);
    put(&fake, &[checkpoint("cp-del")]);
    assert!(storage.delete("cp-del").await.unwrap());
    let batch = fake.batches().remove(0);
    assert_eq!(batch.partition(), json!([WORKFLOW]));
    assert_eq!(batch.operations("Delete"), ["test-workflow_cp-del"]);
    assert_eq!(fake.documents(TABLE), Vec::<Value>::new());
}

#[tokio::test]
async fn test_delete_nonexistent_returns_false() {
    let fake = Fake::new();
    assert!(!storage(&fake).delete("nonexistent").await.unwrap());
    assert!(fake.batches().is_empty());
}

#[tokio::test]
async fn test_delete_cosmos_not_found_returns_false() {
    let fake = Fake::new();
    let storage = storage(&fake);
    put(&fake, &[checkpoint("cp-del")]);
    let faster = |fake: &Fake| fake.remove(TABLE, |_| true);
    fake.trouble(Seen::is_batch, Trouble::Before(Box::new(faster)));
    assert!(!storage.delete("cp-del").await.unwrap());
}

// Ids.

#[tokio::test]
async fn test_list_checkpoint_ids_returns_ids() {
    let fake = Fake::new();
    let storage = storage(&fake);
    let second = at("cp-2", None, "2025-01-02T00:00:00+00:00");
    put(&fake, &[second, checkpoint("cp-1")]);
    assert_eq!(storage.list_ids(WORKFLOW).await.unwrap(), ["cp-1", "cp-2"]);
    // The states stay at the service.
    assert!(
        fake.queries()[0]
            .query()
            .starts_with("SELECT c.checkpoint_id, c.timestamp FROM")
    );
}

#[tokio::test]
async fn test_list_checkpoint_ids_empty_returns_empty() {
    let ids = storage(&Fake::new()).list_ids(WORKFLOW).await.unwrap();
    assert_eq!(ids, Vec::<String>::new());
}

// The whole way.

#[tokio::test]
async fn test_round_trip_preserves_data() {
    let fake = Fake::new();
    let storage = storage(&fake);
    let mut one = at(
        "cp-roundtrip",
        Some("cp-parent"),
        "2025-01-01T00:00:00+00:00",
    );
    one.state = [
        ("key".to_owned(), json!("value")),
        ("nested".to_owned(), json!({ "a": 1 })),
    ]
    .into_iter()
    .collect();
    one.metadata.insert("superstep".into(), json!(3));
    one.iteration_count = 5;
    storage.save(&one).await.unwrap();
    let loaded = storage.load("cp-roundtrip").await.unwrap();
    assert_eq!(loaded.previous_checkpoint_id.as_deref(), Some("cp-parent"));
    assert_eq!(loaded.version, "1.0");
    let json = |one: &WorkflowCheckpoint| serde_json::to_value(one).unwrap();
    assert_eq!(json(&loaded), json(&one));
}

/// Run it with `--ignored` and the variables `AZURE_COSMOS_*` of an account or an emulator. The database must exist. The name of the
/// container is only the start of the name of a new one.
#[tokio::test]
#[ignore = "needs an Azure Cosmos DB account or its emulator"]
async fn test_cosmos_checkpoint_storage_roundtrip_with_emulator() {
    with_container(roundtrip).await;
}

async fn roundtrip(container: String) {
    let storage = CosmosCheckpointStorage::builder().container(container);
    let storage = storage.build().unwrap();
    let workflow = uuid::Uuid::new_v4().to_string();
    let named = |id: &str, previous: Option<&str>, timestamp: &str| {
        let mut one = at(&format!("{workflow}-{id}"), previous, timestamp);
        one.workflow_name.clone_from(&workflow);
        one
    };
    let first = named("1", None, "2025-01-01T00:00:00+00:00");
    let second = named("2", Some(&first.checkpoint_id), "2025-01-02T00:00:00+00:00");
    storage.save(&first).await.unwrap();
    storage.save(&second).await.unwrap();

    let loaded = storage.load(&first.checkpoint_id).await.unwrap();
    assert_eq!(loaded.workflow_name, workflow);
    assert_eq!(storage.list(&workflow).await.unwrap().len(), 2);
    let latest = storage.latest(&workflow).await.unwrap().unwrap();
    assert_eq!(latest.checkpoint_id, second.checkpoint_id);
    assert!(storage.delete(&first.checkpoint_id).await.unwrap());
    assert!(!storage.delete(&first.checkpoint_id).await.unwrap());
    let left = storage.list_ids(&workflow).await.unwrap();
    assert_eq!(left, [second.checkpoint_id]);
    assert!(storage.list("another-workflow").await.unwrap().is_empty());
}
