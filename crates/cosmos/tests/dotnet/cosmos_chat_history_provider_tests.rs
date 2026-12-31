//! `CosmosChatHistoryProviderTests.cs`

use agent_framework_core::types::{Message, Role};
use agent_framework_core::{HistoryStore, Session, Turn};
use agent_framework_cosmos::{CosmosHistory, CosmosHistoryBuilder};
use serde_json::json;

use super::{builder, credentials, hierarchical, numbered, owned, owner, session, simple, texts};
use crate::support::Fake;

/// The key of the Python version: a container that both use keeps the same messages.
#[test]
fn state_keys_returns_default_key_when_no_state_key_provided() {
    assert_eq!(simple(&Fake::new()).id(), "azure_cosmos_history");
}

#[tokio::test]
async fn invoked_async_with_single_message_should_add_message_async() {
    let fake = Fake::new();
    let store = simple(&fake);
    store
        .save(&session(), &["Hello, world!".into()])
        .await
        .unwrap();
    let messages = store.load(&session()).await.unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].text(), "Hello, world!");
    assert_eq!(messages[0].role, Role::USER);
}

#[tokio::test]
async fn invoked_async_with_null_message_ttl_should_persist_without_ttl_property_async() {
    let fake = Fake::new();
    simple(&fake)
        .save(&session(), &["No TTL".into()])
        .await
        .unwrap();
    assert!(fake.documents("messages")[0].get("ttl").is_none());
    assert!(fake.spec("messages").get("defaultTtl").is_none());

    let time = std::time::Duration::from_mins(1);
    let store = builder(&fake, "short").message_ttl(time).build().unwrap();
    store.save(&session(), &["TTL".into()]).await.unwrap();
    assert_eq!(fake.documents("short")[0]["ttl"], 60);
    // Without this setting of the container the service ignores the time of a message.
    assert_eq!(fake.spec("short")["defaultTtl"], -1);
}

#[tokio::test]
async fn invoked_async_with_multiple_messages_should_add_all_messages_async() {
    let fake = Fake::new();
    let store = simple(&fake);
    let messages = [
        Message::user("First message"),
        Message::assistant("Second message"),
        Message::user("Third message"),
        Message::system("System context message"),
        Message::assistant("Response message"),
    ];
    store.save(&session(), &messages).await.unwrap();
    assert_eq!(store.load(&session()).await.unwrap(), messages);
}

#[tokio::test]
async fn invoking_async_with_conversation_isolation_should_only_return_messages_for_conversation_async()
 {
    let fake = Fake::new();
    let store = simple(&fake);
    let (one, two) = (Session::with_id("one"), Session::with_id("two"));
    store
        .save(&one, &["Message for conversation 1".into()])
        .await
        .unwrap();
    store
        .save(&two, &["Message for conversation 2".into()])
        .await
        .unwrap();
    assert_eq!(texts(&store, &one).await, ["Message for conversation 1"]);
    assert_eq!(texts(&store, &two).await, ["Message for conversation 2"]);
}

#[tokio::test]
async fn full_workflow_add_and_get_should_work_correctly_async() {
    let fake = Fake::new();
    let messages = [
        Message::system("You are a helpful assistant."),
        Message::user("Hello!"),
        Message::assistant("Hi there!"),
    ];
    simple(&fake).save(&session(), &messages).await.unwrap();
    // Another process.
    let store = simple(&fake);
    assert_eq!(store.load(&session()).await.unwrap(), messages);
    store.save(&session(), &["Next".into()]).await.unwrap();
    assert_eq!(texts(&store, &session()).await[2..], ["Hi there!", "Next"]);
}

#[tokio::test]
async fn dispose_multiple_calls_should_not_throw() {
    let fake = Fake::new();
    let store = simple(&fake);
    store.save(&session(), &numbered(1)).await.unwrap();
    store.close().await;
    store.close().await;
}

fn assert_hierarchical(builder: CosmosHistoryBuilder, fake: &Fake) {
    let store: CosmosHistory = builder.owner(|_| Ok(owner("user"))).build().unwrap();
    assert_eq!(
        (store.database_name(), store.container_name()),
        ("db1", "threads")
    );
    assert_eq!(fake.seen().len(), 0);
}

#[test]
fn constructor_with_hierarchical_connection_string_should_create_instance() {
    let (fake, [key, _]) = (Fake::new(), credentials());
    assert_hierarchical(owned(&fake, "threads", key), &fake);
}

#[test]
fn constructor_with_hierarchical_endpoint_should_create_instance() {
    let (fake, [_, token]) = (Fake::new(), credentials());
    assert_hierarchical(owned(&fake, "threads", token), &fake);
}

#[test]
fn constructor_with_hierarchical_cosmos_client_should_create_instance() {
    let fake = Fake::new();
    assert_hierarchical(builder(&fake, "threads"), &fake);
}

#[tokio::test]
async fn invoked_async_with_hierarchical_partitioning_should_add_message_with_metadata_async() {
    let fake = Fake::new();
    let store = hierarchical(&fake, "user");
    store.save(&session(), &["Hello".into()]).await.unwrap();
    assert_eq!(texts(&store, &session()).await, ["Hello"]);
    let key = &fake.spec("threads")["partitionKey"];
    assert_eq!(
        key["paths"],
        json!(["/tenant_id", "/user_id", "/session_id"])
    );
    assert_eq!(
        (&key["kind"], &key["version"]),
        (&json!("MultiHash"), &json!(2))
    );
    let document = &fake.documents("threads")[0];
    assert_eq!(document["tenant_id"], "tenant");
    assert_eq!(document["user_id"], "user");
    assert_eq!(document["session_id"], "conversation");
}

#[tokio::test]
async fn invoked_async_with_hierarchical_multiple_messages_should_add_all_messages_async() {
    let fake = Fake::new();
    let store = hierarchical(&fake, "user");
    store.save(&session(), &numbered(3)).await.unwrap();
    assert_eq!(store.load(&session()).await.unwrap(), numbered(3));
}

#[tokio::test]
async fn invoking_async_with_hierarchical_partition_isolation_should_isolate_messages_by_user_id_async()
 {
    let fake = Fake::new();
    let (one, two) = (hierarchical(&fake, "user-1"), hierarchical(&fake, "user-2"));
    one.save(&session(), &["Message from user 1".into()])
        .await
        .unwrap();
    two.save(&session(), &["Message from user 2".into()])
        .await
        .unwrap();
    assert_eq!(texts(&one, &session()).await, ["Message from user 1"]);
    assert_eq!(texts(&two, &session()).await, ["Message from user 2"]);
}

/// The owner comes from the state of the session here, as a program with one store for all people does it.
#[tokio::test]
async fn state_bag_with_hierarchical_partitioning_should_preserve_state_across_provider_instances_async()
 {
    let fake = Fake::new();
    let store = || {
        let builder = builder(&fake, "threads");
        let builder = builder.owner(|session| {
            let user: Option<String> = session.get("user")?;
            Ok(owner(&user.unwrap_or_default()))
        });
        builder.build().unwrap()
    };
    let session = Session::new();
    session.set("user", "user-7".to_owned());
    store().save(&session, &["Hello".into()]).await.unwrap();

    let saved = serde_json::to_string(&session).unwrap();
    let session: Session = serde_json::from_str(&saved).unwrap();
    assert_eq!(texts(&store(), &session).await, ["Hello"]);
}

#[tokio::test]
async fn hierarchical_and_simple_partitioning_should_coexist_async() {
    let fake = Fake::new();
    let (simple, hierarchical) = (simple(&fake), hierarchical(&fake, "user"));
    simple.save(&session(), &["Simple".into()]).await.unwrap();
    hierarchical
        .save(&session(), &["Hierarchical".into()])
        .await
        .unwrap();
    assert_eq!(texts(&simple, &session()).await, ["Simple"]);
    assert_eq!(texts(&hierarchical, &session()).await, ["Hierarchical"]);
}

/// Here also the order is right: .NET loses it for messages of the same second.
#[tokio::test]
async fn get_messages_async_with_messages_should_return_all_messages_across_pages_async() {
    let fake = Fake::new();
    let store = builder(&fake, "messages").page_size(2).build().unwrap();
    store.save(&session(), &numbered(5)).await.unwrap();
    fake.forget();
    assert_eq!(store.load(&session()).await.unwrap(), numbered(5));
    assert_eq!(fake.queries().len(), 3);
}

/// There is no filter in Rust. The mark of the source is only on messages in a run, never in the store.
#[tokio::test]
async fn get_messages_async_does_not_apply_invocation_filter_or_source_attribution_async() {
    let fake = Fake::new();
    let store = simple(&fake);
    store.save(&session(), &numbered(2)).await.unwrap();
    let messages = store.load(&session()).await.unwrap();
    assert!(
        messages
            .iter()
            .all(|message| message.additional_properties.is_empty())
    );
    let mut turn = Turn::default();
    turn.add_messages(store.id(), messages);
    let marked = &turn.context()[0].1[0];
    let mark = &marked.additional_properties["_attribution"];
    assert_eq!(mark["source_id"], "azure_cosmos_history");
}

#[tokio::test]
async fn get_messages_async_after_dispose_should_throw_object_disposed_exception_async() {
    let fake = Fake::new();
    let store = simple(&fake);
    store.close().await;
    let error = store.load(&session()).await.unwrap_err();
    assert!(error.message().contains("closed"), "{error}");
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn max_messages_to_retrieve_should_limit_and_return_most_recent_async() {
    let fake = Fake::new();
    let store = builder(&fake, "messages").max_messages(5).build().unwrap();
    store.save(&session(), &numbered(10)).await.unwrap();
    assert_eq!(store.load(&session()).await.unwrap(), numbered(10)[5..]);
    // The other ones are still there.
    assert_eq!(store.count(&session()).await.unwrap(), 10);
}

#[tokio::test]
async fn max_messages_to_retrieve_null_should_return_all_messages_async() {
    let fake = Fake::new();
    let store = simple(&fake);
    store.save(&session(), &numbered(10)).await.unwrap();
    assert_eq!(store.load(&session()).await.unwrap(), numbered(10));
}

#[tokio::test]
async fn get_message_count_async_with_messages_should_return_correct_count_async() {
    let fake = Fake::new();
    let store = simple(&fake);
    store.save(&session(), &numbered(5)).await.unwrap();
    store
        .save(&Session::with_id("other"), &numbered(2))
        .await
        .unwrap();
    assert_eq!(store.count(&session()).await.unwrap(), 5);
}

#[tokio::test]
async fn get_message_count_async_with_no_messages_should_return_zero_async() {
    assert_eq!(simple(&Fake::new()).count(&session()).await.unwrap(), 0);
}

#[tokio::test]
async fn clear_messages_async_with_messages_should_delete_and_return_count_async() {
    let fake = Fake::new();
    let store = simple(&fake);
    let other = Session::with_id("other");
    store.save(&session(), &numbered(3)).await.unwrap();
    store.save(&other, &numbered(1)).await.unwrap();
    assert_eq!(store.clear(&session()).await.unwrap(), 3);
    assert_eq!(store.count(&session()).await.unwrap(), 0);
    assert_eq!(store.load(&session()).await.unwrap(), []);
    assert_eq!(store.count(&other).await.unwrap(), 1);
}

#[tokio::test]
async fn clear_messages_async_with_no_messages_should_return_zero_async() {
    let fake = Fake::new();
    assert_eq!(simple(&fake).clear(&session()).await.unwrap(), 0);
    assert_eq!(fake.batches().len(), 0);
}
