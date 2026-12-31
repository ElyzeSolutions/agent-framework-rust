//! `AzureBlobAgentSessionStoreKeyTests.cs`

use agent_framework_agent::SessionStore;
use agent_framework_core::types::{Error, ErrorKind};

use crate::support::{Service, key, session};

fn check(error: &Error, service: &Service) {
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("'agent'"));
    assert!(service.transport.sent().is_empty());
}

#[tokio::test]
async fn save_session_async_key_without_agent_id_throws_async() {
    let service = Service::new();
    let key = key("session-1", &[("user", "user-1")]);
    let end = service.store().save(&key, &session("one")).await;
    check(&end.unwrap_err(), &service);
}

#[tokio::test]
async fn get_session_async_key_without_agent_id_throws_async() {
    let service = Service::new();
    let end = service.store().load(&key("session-1", &[])).await;
    check(&end.unwrap_err(), &service);
}

#[tokio::test]
async fn delete_session_async_key_without_agent_id_throws_async() {
    let service = Service::new();
    let end = service.store().delete(&key("session-1", &[])).await;
    check(&end.unwrap_err(), &service);
}
