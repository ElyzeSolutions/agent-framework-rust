//! `AzureBlobAgentHostBuilderExtensionsTests.cs`

use std::sync::Arc;

use agent_framework_agent::SessionStore;
use agent_framework_hosting::AgentState;
use agent_framework_testkit::{HttpReply, ScriptedAgent, in_time};
use http::Method;

use crate::support::{Service, Trouble, key, session};

/// .NET makes the container before the first read. Here the first write does it.
#[tokio::test]
async fn with_azure_blob_session_store_cancelled_read_does_not_interrupt_shared_initialization_async()
 {
    let service = Service::new();
    let store = service.store();
    let (first, second) = (key("1", &[("agent", "a")]), key("2", &[("agent", "a")]));
    // The write finds no container, and then the service is silent.
    service.trouble(
        Method::PUT,
        Trouble::Before(crate::support::refused(404, "ContainerNotFound")),
    );
    service.trouble(Method::PUT, Trouble::Before(HttpReply::Silent));
    let dropped = {
        let (store, key) = (store.clone(), first.clone());
        tokio::spawn(async move { store.save(&key, &session("one")).await })
    };
    while service.count("PUT") < 2 {
        tokio::task::yield_now().await;
    }
    dropped.abort();
    assert!(dropped.await.unwrap_err().is_cancelled());

    in_time(store.save(&second, &session("two"))).await.unwrap();
    assert!(store.load(&second).await.unwrap().is_some());
    assert!(store.load(&first).await.unwrap().is_none());
}

#[tokio::test]
async fn with_azure_blob_session_store_registers_singleton_store() {
    let store: Arc<dyn SessionStore> = Arc::new(Service::new().store());
    let state = AgentState::new(ScriptedAgent::saying("ok")).sessions(Arc::clone(&store));
    assert!(Arc::ptr_eq(state.session_store(), &store));
    assert!(Arc::ptr_eq(state.clone().session_store(), &store));
}

#[tokio::test]
async fn with_azure_blob_session_store_configured_prefix_qualifies_blob_name_async() {
    let service = Service::new();
    let key = key("session-1", &[("agent", "assistant")]);
    service.store().delete(&key).await.unwrap();
    let store = service.store().name_prefix("/tenant/sessions/").unwrap();
    store.delete(&key).await.unwrap();

    let paths = service.transport.paths();
    let names: Vec<_> = paths
        .iter()
        .map(|path| path.strip_prefix("DELETE sessions/").unwrap())
        .collect();
    assert_eq!(names.len(), 2);
    assert_eq!(names[1], format!("tenant/sessions/{}", names[0]));
}
