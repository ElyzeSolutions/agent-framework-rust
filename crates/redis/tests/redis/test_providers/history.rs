//! How a history is made.

use agent_framework_core::History;
use agent_framework_core::telemetry::FreshProcess;
use agent_framework_redis::redis::Client;
use agent_framework_redis::{RedisConnection, RedisHistory, RedisSettings};
use agent_framework_types::{ErrorKind, Message};

use crate::support::Fake;
use crate::support::talk::{KEY, builder, history, load, s1, save, seed};

/// The numbers of the marked features. Redis is 68, as in Python.
#[tokio::test]
async fn test_empty_history_save_marks_redis_used() {
    let process = FreshProcess::start();
    let fake = Fake::new().await;
    let store = history(&fake);
    assert_eq!(process.token(), None);
    save(&store, &[]).await;
    assert_eq!(process.token(), Some(token_of(68)));
    assert_eq!(fake.connections(), 0);
}

/// Each number is one bit, the first one is the last bit of the last digit.
fn token_of(number: usize) -> String {
    format!("v1.{:x}{}", 1 << (number % 4), "0".repeat(number / 4))
}

mod test_redis_history_provider_init {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn test_basic_construction() {
        let settings = RedisSettings::new().url("redis://localhost:6379");
        let connection = RedisConnection::new(&settings).unwrap();
        let store = RedisHistory::builder(connection);
        let store = store.source_id("memory").application_id("test-app");
        let store = store.build().unwrap();
        let key = store.key_of(&s1());
        assert!(key.starts_with("chat_messages|"), "{key}");
        assert!(format!("{store:?}").contains("max_messages: None"));
        let history = History::new(store);
        assert_eq!(history.store.id(), "memory");
        assert!(history.load && history.save_input && history.save_answers);
    }

    /// What of a run is loaded and saved belongs to the agent and not to the store.
    #[tokio::test]
    async fn test_custom_params() {
        let fake = Fake::new().await;
        let store = builder(&fake).key_prefix("custom").max_messages(50);
        let store = store.build().unwrap();
        let key = store.key_of(&s1());
        assert_eq!(key, KEY.replace("chat_messages", "custom"));
        assert!(format!("{store:?}").contains("max_messages: Some(50)"));
        let mut history = History::new(store);
        history.load = false;
        history.save_input = false;
        history.save_answers = false;
        assert_eq!(history.store.id(), "mem");
    }

    fn token() -> Arc<str> {
        Arc::from("token-1")
    }

    #[test]
    fn test_both_url_and_credential_raises() {
        let settings = RedisSettings::new().url("redis://user:password@localhost:6379");
        let error = RedisConnection::with_token(&settings, token()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains("mutually exclusive"), "{error}");
        assert!(!format!("{error:?}").contains("password@"), "{error:?}");
    }

    #[test]
    fn test_credential_provider_without_host_raises() {
        let error = RedisConnection::with_token(&RedisSettings::new(), token()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::SettingNotFound);
        assert!(error.message().contains("host"), "{error}");
    }

    #[tokio::test]
    async fn test_credential_provider_with_host() {
        let fake = Fake::new().await;
        let url = fake.url().replace("redis://", "redis://person@");
        let settings = RedisSettings::new().url(url);
        let connection = RedisConnection::with_token(&settings, token()).unwrap();
        let store = RedisHistory::builder(connection).application_id("test-app");
        load(&store.build().unwrap()).await;
        assert_eq!(fake.texts("AUTH"), ["AUTH person token-1"]);
    }

    #[tokio::test]
    async fn test_borrowed_client_is_used_directly() {
        let fake = Fake::new().await;
        seed(&fake, &[Message::user("hello")]);
        let client = Client::open(fake.url()).unwrap();
        let store = RedisHistory::builder(RedisConnection::with_client(&client));
        let store = store.source_id("mem").application_id("test-app");
        assert_eq!(load(&store.build().unwrap()).await.len(), 1);
    }

    #[tokio::test]
    async fn test_borrowed_client_keeps_provider_scoping_and_retention() {
        let fake = Fake::new().await;
        let client = Client::open(fake.url()).unwrap();
        let store = RedisHistory::builder(RedisConnection::with_client(&client))
            .application_id("app")
            .tenant_id("tenant")
            .agent_id("agent")
            .max_messages(7)
            .key_prefix("hist")
            .build()
            .unwrap();
        assert!(format!("{store:?}").contains("max_messages: Some(7)"));
        let key = store.key_of(&s1());
        assert_eq!(key, "hist|v2|tenant|app|agent|redis_memory|s1");
    }
}
