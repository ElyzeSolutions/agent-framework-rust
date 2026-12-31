//! .NET: `JsonSerializationTests.cs`.

use std::sync::Arc;

use agent_framework_workflows::{
    CheckpointStorage as _, InMemoryCheckpointStorage, WorkflowCheckpoint,
};
use serde_json::Value;

use super::helpers::{asking, done};

/// The same JSON with the keys of each object in the opposite order.
fn turned(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_unstable_by(|one, other| other.cmp(one));
            let part =
                |key: &&String| format!("{}:{}", Value::from(key.as_str()), turned(&map[*key]));
            let parts: Vec<String> = keys.iter().map(part).collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(turned).collect();
            format!("[{}]", parts.join(","))
        }
        simple => simple.to_string(),
    }
}

#[tokio::test]
async fn test_out_of_order_metadata_properties_with_option_enabled_succeeds() {
    let workflow = asking();
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let run = workflow.run("Name?".to_owned());
    done(run.storage(Arc::<InMemoryCheckpointStorage>::clone(&storage))).await;
    let id = workflow.last_checkpoint_id().unwrap();
    let checkpoint = storage.load(&id).await.unwrap();
    let text = turned(&serde_json::to_value(&checkpoint).unwrap());
    // The type of a value stands behind the value now.
    assert!(
        text.contains(r#""value":"Name?","type":"string""#),
        "{text}"
    );

    let other = Arc::new(InMemoryCheckpointStorage::new());
    let read: WorkflowCheckpoint = serde_json::from_str(&text).unwrap();
    other.save(&read).await.unwrap();
    let next = asking().resume().checkpoint(id).storage(other);
    let result = done(next.answer("asked", "Ada".to_owned())).await;
    assert_eq!(result.outputs::<String>(), ["Name? Ada"]);
}
