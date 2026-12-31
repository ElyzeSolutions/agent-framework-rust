//! `CosmosDBExtensionsTests.cs`

use agent_framework_core::{HistoryStore, Session};
use serde_json::json;

use super::{credentials, hierarchical, numbered, owned, session, simple};
use crate::support::{Fake, Seen};

#[tokio::test]
async fn with_cosmos_db_chat_history_provider_configures_owned_client_routing() {
    for credential in credentials() {
        let fake = Fake::new();
        let store = owned(&fake, "archive", credential).build().unwrap();
        assert_eq!(
            (store.database_name(), store.container_name()),
            ("db1", "archive")
        );
        store.save(&session(), &numbered(1)).await.unwrap();
        assert_eq!(fake.batches()[0].path, "dbs/db1/colls/archive/docs");
    }
}

#[tokio::test]
async fn with_cosmos_db_chat_history_provider_routes_writes_by_session_async() {
    for has_owner in [false, true] {
        let fake = Fake::new();
        let store = if has_owner {
            hierarchical(&fake, "user")
        } else {
            simple(&fake)
        };
        // A new session has its own id.
        let (first, second) = (Session::new(), Session::new());
        assert_ne!(first.id(), second.id());
        store.save(&first, &["Hello".into()]).await.unwrap();
        store
            .save(&first, &["Hello".into(), "Again".into()])
            .await
            .unwrap();
        store.save(&second, &["Hello".into()]).await.unwrap();
        let keys: Vec<_> = fake.batches().iter().map(Seen::partition).collect();
        let expected = [&first, &first, &second].map(|session| {
            if has_owner {
                json!(["tenant", "user", session.id()])
            } else {
                json!([session.id()])
            }
        });
        assert_eq!(keys, expected);
    }
}
