//! Values that a checkpoint must give back as they were. Python keeps other types than JSON as pickled bytes. Here each type has a
//! JSON form, and the reader names the type that it wants.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::time::{Duration, SystemTime};

use agent_framework_workflows::{
    CheckpointStorage, DataType, DataValue, RequestInfo, WorkflowCheckpoint, WorkflowData,
    WorkflowMessage,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{empty, round_trip};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolApproval {
    pub tool_name: String,
    pub arguments: BTreeMap<String, Value>,
    pub timestamp: SystemTime,
}

impl WorkflowData for ToolApproval {
    fn data_type() -> DataType {
        DataType::named("tool_approval_request")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Custom {
    pub name: String,
    pub value: i64,
    pub tags: Vec<String>,
}

/// A point in time with parts of a second.
pub fn time() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::new(1_749_983_445, 123_456_789)
}

/// Saves a value in the state and reads it again as its type.
async fn keeps<T>(storage: &dyn CheckpointStorage, value: &T)
where
    T: Debug + PartialEq + Serialize + DeserializeOwned + Sync,
{
    let mut one = empty("test-workflow");
    let json = serde_json::to_value(value).unwrap();
    one.state.insert("nested".into(), json!({ "value": json }));
    let mut loaded = round_trip(storage, &one).await;
    let read: T = serde_json::from_value(loaded.state["nested"]["value"].take()).unwrap();
    assert_eq!(read, *value);
}

pub async fn native_types(storage: &dyn CheckpointStorage) {
    let value = json!({
        "string": "hello world", "integer": 42, "negative_int": -100, "float": 3.25, "negative_float": -2.5,
        "bool_true": true, "bool_false": false, "null_value": null, "list": [1, "two", 3.5], "dict": { "a": { "b": [] } },
        "large": 9_007_199_254_740_993_i64, "unicode": "Hello 世界",
    });
    keeps(storage, &value).await;
}

pub async fn times(storage: &dyn CheckpointStorage) {
    keeps(storage, &time()).await;
    keeps(storage, &SystemTime::now()).await;
}

pub async fn structs(storage: &dyn CheckpointStorage) {
    let tags = ["a", "b", "c"].map(Into::into).into();
    let value = Custom {
        name: "test".into(),
        value: 42,
        tags,
    };
    keeps(storage, &value).await;
}

pub async fn tuples_and_sets(storage: &dyn CheckpointStorage) {
    keeps(storage, &(1, "two".to_owned(), 3.5, None::<i64>)).await;
    keeps(storage, &BTreeSet::from([1, 2, 3])).await;
    keeps(storage, &((10, 20, 30),)).await;
}

pub async fn nested(storage: &dyn CheckpointStorage) {
    type Mixed = (
        String,
        i64,
        f64,
        bool,
        Option<i64>,
        SystemTime,
        (i64, i64, i64),
    );
    let mixed: Mixed = ("string".into(), 42, 3.5, true, None, time(), (7, 8, 9));
    let deep = BTreeMap::from([("level2".to_owned(), vec![(1, time()), (2, time())])]);
    keeps(storage, &(deep, mixed)).await;
}

pub async fn bytes(storage: &dyn CheckpointStorage) {
    keeps(storage, &vec![0_u8, 1, 2, 255, 254, 253]).await;
    keeps(storage, &"Hello 世界".as_bytes().to_vec()).await;
}

pub async fn empties(storage: &dyn CheckpointStorage) {
    let value = json!({ "empty_dict": {}, "empty_list": [], "nested_empty": { "inner_dict": {}, "inner_list": [] } });
    keeps(storage, &value).await;
    keeps(storage, &()).await;
}

pub async fn messages(storage: &dyn CheckpointStorage) {
    let mut one = empty("test-workflow");
    let approval = approval();
    let first = WorkflowMessage::new(DataValue::new(approval.clone()), "source").to("target");
    let second = WorkflowMessage::new(DataValue::new(vec![1_i64, 2, 3]), "s2");
    let third = WorkflowMessage::new(DataValue::new("simple string".to_owned()), "s3").to("t3");
    one.messages.insert("executor1".into(), vec![first, second]);
    one.messages.insert("executor2".into(), vec![third]);

    let loaded = round_trip(storage, &one).await;
    let [first, second] = &loaded.messages["executor1"][..] else {
        panic!("two messages are missing");
    };
    let third = &loaded.messages["executor2"][0];
    assert_eq!(first.data.get::<ToolApproval>(), Some(approval));
    assert_eq!(first.source_id, "source");
    assert_eq!(first.target_id.as_deref(), Some("target"));
    assert_eq!(second.data.get::<Vec<i64>>(), Some(vec![1, 2, 3]));
    assert_eq!((&*second.source_id, &second.target_id), ("s2", &None));
    let text = third.data.get::<String>();
    assert_eq!(text.as_deref(), Some("simple string"));
    assert_eq!(third.target_id.as_deref(), Some("t3"));
}

fn approval() -> ToolApproval {
    ToolApproval {
        tool_name: "search".into(),
        arguments: BTreeMap::from([("query".into(), "test".into())]),
        timestamp: time(),
    }
}

fn request(id: &str, data: DataValue, response_type: DataType) -> RequestInfo {
    RequestInfo {
        request_id: id.into(),
        source_executor_id: format!("source of {id}"),
        data,
        response_type,
    }
}

pub async fn requests(storage: &dyn CheckpointStorage) {
    let mut one = empty("test-workflow");
    let question = DataValue::new("What is your name?".to_owned());
    for request in [
        request("req123", question, String::data_type()),
        request("req456", DataValue::new(approval()), bool::data_type()),
    ] {
        let id = request.request_id.clone();
        one.pending_request_info_events.insert(id, request);
    }
    let loaded = round_trip(storage, &one).await;
    let first = &loaded.pending_request_info_events["req123"];
    assert_eq!(first.source_executor_id, "source of req123");
    let question = first.data.get::<String>();
    assert_eq!(question.as_deref(), Some("What is your name?"));
    assert_eq!(first.response_type, String::data_type());
    let second = &loaded.pending_request_info_events["req456"];
    assert_eq!(second.data.get::<ToolApproval>(), Some(approval()));
    assert_eq!(second.response_type, bool::data_type());
}

pub async fn full(storage: &dyn CheckpointStorage) {
    let mut one: WorkflowCheckpoint = super::custom();
    one.previous_checkpoint_id = Some("previous-checkpoint-id".into());
    let state = json!({ "exec1": { "counter": 5, "history": ["a", "b", "c"] } });
    one.state.insert("_executor_state".into(), state);
    let request = request("req1", DataValue::new(approval()), bool::data_type());
    one.pending_request_info_events
        .insert("req1".into(), request);
    let loaded = round_trip(storage, &one).await;
    let previous = loaded.previous_checkpoint_id.as_deref();
    assert_eq!(previous, Some("previous-checkpoint-id"));
    let request = &loaded.pending_request_info_events["req1"];
    assert_eq!(request.data.get::<ToolApproval>(), Some(approval()));
}
