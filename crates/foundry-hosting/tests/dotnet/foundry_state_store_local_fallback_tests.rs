//! `FoundryStateStoreLocalFallbackTests.cs`: on your own machine the state is in files, and nobody signs in.

use std::sync::Arc;

use agent_framework_agent::SessionKey;
use agent_framework_core::{Environment, Session};
use agent_framework_foundry_hosting::{
    CheckpointStores as _, FoundryCheckpoints, FoundrySessions, HostConfig, LocalStateStores,
    RequestContext, SessionStores as _, StateStores,
};
use agent_framework_workflows::WorkflowCheckpoint;

#[tokio::test]
async fn stores_without_credential_round_trip_through_the_sdk_local_fallback_async() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().to_str().unwrap();
    let environment = Environment::empty().with("AGENTSERVER_STATE_ROOT", path);
    let config = HostConfig::read(&environment).unwrap();
    assert!(!config.is_hosted);
    // Each request has stores of its own, as after a new start of the program.
    let stores = || Arc::new(LocalStateStores::of(&config)) as Arc<dyn StateStores>;
    let request = RequestContext::default();

    let sessions = || FoundrySessions::new(stores()).for_request(None, &request);
    let key = SessionKey::new("conversation-1").unwrap();
    let session = Session::new();
    session.set("session", "saved".to_owned());
    sessions().save(&key, &session).await.unwrap();
    let restored = sessions().load(&key).await.unwrap().unwrap();
    assert_eq!(restored.get("session").unwrap(), Some("saved".to_owned()));

    let checkpoints = || {
        let all = FoundryCheckpoints::new(stores());
        all.for_request(None, "workflow-session-1", &request)
            .unwrap()
    };
    let mut checkpoint = WorkflowCheckpoint::new("workflow", "hash");
    checkpoint.state.insert("step".to_owned(), 1.into());
    let id = checkpoints().save(&checkpoint).await.unwrap();
    let restored = checkpoints().load(&id).await.unwrap();
    assert_eq!(restored.state["step"], 1);
    assert!(root.path().join("state_stores").is_dir());
}
