//! `CosmosChatHistoryProviderPartitionKeyTests.cs`

use std::sync::{Arc, Mutex};

use agent_framework_core::HistoryStore;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_cosmos::CosmosHistory;
use serde_json::{Value, json};

use super::{builder, hierarchical, session, simple};
use crate::support::{Fake, Seen};

/// In Rust the owner is always complete: a tenant without a person is an error, not a silent change to another key.
#[tokio::test]
async fn invoked_async_persists_metadata_independently_of_partition_key_async() {
    let fake = Fake::new();
    simple(&fake)
        .save(&session(), &["Hello".into()])
        .await
        .unwrap();
    let with_owner = hierarchical(&fake, "user");
    with_owner
        .save(&session(), &["Hello".into()])
        .await
        .unwrap();

    let keys: Vec<_> = fake.batches().iter().map(Seen::partition).collect();
    assert_eq!(
        keys,
        [
            json!(["conversation"]),
            json!(["tenant", "user", "conversation"])
        ]
    );
    let simple = &fake.documents("messages")[0];
    assert_eq!(simple["session_id"], "conversation");
    assert_eq!(
        (&simple["tenant_id"], &simple["user_id"]),
        (&Value::Null, &Value::Null)
    );
    let owned = &fake.documents("threads")[0];
    assert_eq!(owned["session_id"], "conversation");
    assert_eq!(
        (&owned["tenant_id"], &owned["user_id"]),
        (&json!("tenant"), &json!("user"))
    );
}

#[tokio::test]
async fn invoked_async_custom_partition_key_is_used_for_transactional_batch_async() {
    let fake = Fake::new();
    let store = hierarchical(&fake, "user");
    store
        .save(&session(), &["Hello".into(), "World".into()])
        .await
        .unwrap();
    let batches = fake.batches();
    assert_eq!(batches.len(), 1);
    assert_eq!(
        batches[0].partition(),
        json!(["tenant", "user", "conversation"])
    );
    let documents = batches[0].operations("Create");
    assert_eq!(documents.len(), 2);
    for document in documents {
        assert_eq!(document["tenant_id"], "tenant");
        assert_eq!(document["user_id"], "user");
        assert_eq!(document["session_id"], "conversation");
    }
}

#[tokio::test]
async fn read_operations_invoke_custom_partition_key_factory_async() {
    let fake = Fake::new();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sessions = Arc::clone(&seen);
    let store = builder(&fake, "threads").owner(move |session| {
        sessions.lock().unwrap().push(session.id().to_owned());
        Err(Error::new(ErrorKind::Content, "Custom owner"))
    });
    let store = store.build().unwrap();
    let session = session();
    for error in [
        store.load(&session).await.unwrap_err(),
        store.count(&session).await.unwrap_err(),
        store.clear(&session).await.unwrap_err(),
    ] {
        assert_eq!(error.message(), "Custom owner");
    }
    assert_eq!(*seen.lock().unwrap(), ["conversation"; 3]);
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn clear_messages_async_skips_empty_ids_and_executes_only_nonempty_batches_async() {
    let fake = Fake::new();
    fake.history_table();
    for id in ["", "message-one", "message-two"] {
        let document = json!({
            "id": id, "session_id": "conversation", "source_id": "azure_cosmos_history",
        });
        fake.put("history", document);
    }
    let store = builder(&fake, "history").page_size(1).build().unwrap();
    assert_eq!(store.clear(&session()).await.unwrap(), 2);
    let batches = fake.batches();
    assert_eq!(batches.len(), 1);
    assert_eq!(
        batches[0].operations("Delete"),
        ["message-one", "message-two"]
    );
    let query = &fake.queries()[0];
    assert_eq!(query.partition(), json!(["conversation"]));
    assert_eq!(query.header("x-ms-max-item-count"), "1");
    // Only an empty id is left, so there is nothing to send.
    assert_eq!(store.clear(&session()).await.unwrap(), 0);
    assert_eq!(fake.batches().len(), 1);
}

#[tokio::test]
async fn dispose_respects_client_ownership_option() {
    for owns in [false, true] {
        let fake = Fake::new();
        let client = fake.client();
        let builder = CosmosHistory::builder().client(Arc::clone(&client));
        let builder = builder.database("db1").container("messages");
        builder.owns_client(owns).build().unwrap().close().await;
        assert_eq!(client.create_database("other").await.is_err(), owns);
    }
}
