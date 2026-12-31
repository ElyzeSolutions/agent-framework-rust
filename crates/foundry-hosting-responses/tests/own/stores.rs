//! The stores of the answers follow the same rules.

use std::sync::Arc;

use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::StoreErrorKind;
use agent_framework_foundry_hosting_responses::{
    FileResponses, MemoryResponses, ResponseOwner, ResponseStore,
};
use serde_json::{Value, json};

use crate::support::map;

/// Both stores for your own machine. The folder goes with its value.
fn stores() -> (tempfile::TempDir, [Arc<dyn ResponseStore>; 2]) {
    let folder = tempfile::tempdir().unwrap();
    let files = FileResponses::new(folder.path());
    (
        folder,
        [Arc::new(MemoryResponses::default()), Arc::new(files)],
    )
}

fn message(id: &str) -> JsonMap {
    map(json!({"id": id, "type": "message", "role": "user", "content": id}))
}

/// An answer in a conversation.
fn answer(id: &str, conversation: &str) -> JsonMap {
    map(json!({
        "id": id,
        "status": "completed",
        "conversation": {"id": conversation},
        "output": Value::Array(vec![]),
    }))
}

/// The items of a conversation.
async fn items(store: &dyn ResponseStore, conversation: &str) -> Vec<String> {
    let owner = ResponseOwner::default();
    let ids = store.history(&owner, None, Some(conversation), None).await;
    ids.unwrap()
}

/// The first conversation must never show what somebody says in the second one.
#[tokio::test]
async fn the_id_of_a_deleted_answer_is_not_free_again() {
    let (_folder, stores) = stores();
    let owner = ResponseOwner::default();
    for store in stores {
        let create = |id: &'static str, conversation, item| {
            let input = vec![message(item)];
            store.create(&owner, answer(id, conversation), input, vec![])
        };
        create("resp_1", "conv_a", "msg_a").await.unwrap();
        create("resp_2", "conv_a", "msg_a2").await.unwrap();
        assert!(store.delete(&owner, "resp_1").await.unwrap());
        assert!(!store.delete(&owner, "resp_1").await.unwrap());
        assert_eq!(items(&*store, "conv_a").await, ["msg_a2"]);
        for conversation in ["conv_b", "conv_a"] {
            let error = create("resp_1", conversation, "msg_b").await.unwrap_err();
            assert_eq!(error.kind(), StoreErrorKind::Exists);
        }
        assert_eq!(store.get(&owner, "resp_1").await.unwrap(), None);
        assert_eq!(items(&*store, "conv_a").await, ["msg_a2"]);
        assert_eq!(items(&*store, "conv_b").await, Vec::<String>::new());
        create("resp_3", "conv_b", "msg_b").await.unwrap();
        assert_eq!(items(&*store, "conv_b").await, ["msg_b"]);
        assert_eq!(items(&*store, "conv_a").await, ["msg_a2"]);
        // An answer that went on from the deleted one still has its items.
        let kept = store.items(&owner, &["msg_a".to_owned()]).await.unwrap();
        assert_eq!(kept, [Some(message("msg_a"))]);
    }
}

/// A conversation goes with its last answer, also when somebody deleted this answer before it was the oldest one.
#[tokio::test]
async fn deleted_answers_leave_nothing_in_the_memory() {
    let store = MemoryResponses::new(3);
    let owner = ResponseOwner::default();
    for index in 0..50 {
        let (id, talk) = (format!("resp_{index}"), format!("conv_{index}"));
        for (id, talk) in [(id, talk.as_str()), (format!("same_{index}"), "conv_same")] {
            let input = vec![message(&format!("msg_{id}"))];
            store
                .create(&owner, answer(&id, talk), input, vec![])
                .await
                .unwrap();
            assert!(store.delete(&owner, &id).await.unwrap());
        }
    }
    let state = format!("{store:?}");
    assert_eq!(
        state,
        "MemoryResponses { answers: 3, items: 3, conversations: 0, .. }"
    );
}
