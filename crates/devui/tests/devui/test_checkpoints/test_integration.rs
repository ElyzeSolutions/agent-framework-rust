//! A workflow saves its checkpoints in the conversation.

use std::sync::Arc;

use agent_framework_devui::conversation::Conversations;
use agent_framework_devui::{DevUi, Entity};
use agent_framework_testkit::in_time;
use agent_framework_workflows::{CheckpointStorage as _, RunState};
use serde_json::{Value, json};

use super::{checkpoint, session, workflow};
use crate::site::{Site, of_type};

#[tokio::test]
async fn test_manual_checkpoint_save_via_injected_storage() {
    let (all, workflow) = (Conversations::new(), workflow());
    let conversation = session(&all, "session_test_entity_integration_test1");
    let storage = conversation.checkpoints().clone();
    let run = workflow.run("test".to_owned());
    in_time(run.storage(Arc::new(storage.clone())))
        .await
        .unwrap();
    let before = storage.list(workflow.name()).await.unwrap().len();
    let checkpoint = checkpoint(&workflow, json!({ "injected": true }));
    storage.save(&checkpoint).await.unwrap();
    let ids = storage.list_ids(workflow.name()).await.unwrap();
    assert_eq!(ids.len(), before + 1);
    assert_eq!(ids.last(), Some(&checkpoint.checkpoint_id));
}

/// The checkpoint is good for a real resume over the server.
#[tokio::test]
async fn test_checkpoint_roundtrip_via_storage() {
    let site = Site::new(DevUi::new().entity(Entity::workflow(workflow()).id("asks")));
    let id = site.conversation().await;
    let events = site.run_in("asks", json!("test"), Some(&id)).await;
    let question = of_type(&events, "response.request_info.requested")[0];
    let request_id = question["request_id"].as_str().unwrap();
    let answers = json!({ request_id: { "response": "yes" } });
    let content = json!([{ "type": "workflow_hil_response", "responses": answers }]);
    let input = json!([{ "type": "message", "role": "user", "content": content }]);
    let events = site.run_in("asks", input, Some(&id)).await;
    let last = &events.last().unwrap()["response"];
    assert_eq!(last["output"][0]["content"][0]["text"], "test_approved");
}

#[tokio::test]
async fn test_workflow_auto_saves_checkpoints_to_injected_storage() {
    let (all, workflow) = (Conversations::new(), workflow());
    let conversation = session(&all, "session_test_entity_integration_test3");
    let storage = conversation.checkpoints().clone();
    assert_eq!(storage.items(), Vec::<Value>::new());
    let run = workflow.run("test".to_owned());
    let result = in_time(run.storage(Arc::new(storage.clone())))
        .await
        .unwrap();
    assert_eq!(result.requests().len(), 1);
    let waits = RunState::IdleWithPendingRequests;
    assert_eq!(result.final_state(), Some(waits));
    let saved = storage.list(workflow.name()).await.unwrap();
    assert!(!saved.is_empty());
    assert_eq!(saved[0].workflow_name, workflow.name());
    assert_eq!(storage.summary()["pending_hil_count"], 1);
}
