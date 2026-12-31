//! Python: `core/tests/workflow/test_checkpoint_unrestricted_pickle.py`. A checkpoint holds no code here, so only a few tests stay.

use std::collections::BTreeMap;

use agent_framework_core::types::ErrorKind;
use agent_framework_workflows::{
    CheckpointStorage as _, DataType, DataValue, WorkflowData, WorkflowMessage,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::helpers::TempFolder;
use crate::test_checkpoint::{empty, round_trip};

/// JSON has only texts as keys, so this value has no JSON form.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct NoJson(BTreeMap<Vec<u8>, u8>);

impl WorkflowData for NoJson {
    fn data_type() -> DataType {
        DataType::named("no_json")
    }
}

#[tokio::test]
async fn test_file_storage_wraps_unencodable_state_at_save() {
    let folder = TempFolder::new();
    let mut one = empty("test");
    let value = NoJson(BTreeMap::from([(vec![1], 1)]));
    let message = WorkflowMessage::new(DataValue::new(value), "source");
    one.messages.insert("source".into(), vec![message]);
    let error = folder.storage().save(&one).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
    assert!(error.message().contains("cannot be encoded"), "{error}");
    assert!(std::error::Error::source(&error).is_some());
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 0);
}

#[tokio::test]
async fn test_file_storage_round_trips_marker_shaped_dict_state() {
    let folder = TempFolder::new();
    let mut one = empty("test");
    let data = json!({ "__af_pickled__": "some_value", "__af_type__": "some_type" });
    one.state.insert("data".into(), data);
    round_trip(&*folder.storage(), &one).await;
}
