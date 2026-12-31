//! What goes over the wire.

use std::time::Duration;

use agent_framework_core::{HistoryStore, Session};
use agent_framework_cosmos::{
    ContainerSpec, CosmosClient, CosmosErrorKind, CosmosHistory, Credential, Environment,
    Operation, PartitionKey, Query, RestClient, Scope,
};
use serde_json::json;

use crate::support::{Fake, Seen, Trouble};

fn one(id: &str) -> [Operation; 1] {
    let document = json!({ "id": id, "session_id": "s1" });
    [Operation::Create(document.as_object().unwrap().clone())]
}

#[tokio::test]
async fn a_batch_has_the_form_that_the_service_wants() {
    let fake = Fake::new();
    let container = fake.history_table();
    let results = container.batch(&"s1".into(), &one("1")).await.unwrap();
    assert!(results[0].etag.is_some());
    let seen = fake.seen().remove(0);
    assert_eq!(
        (seen.method.as_str(), seen.path.as_str()),
        ("POST", "dbs/db1/colls/history/docs")
    );
    assert_eq!(seen.header("x-ms-cosmos-batch-atomic"), "True");
    assert_eq!(seen.header("x-ms-version"), "2020-07-15");
    assert_eq!(seen.header("content-type"), "application/json");
    let body =
        json!([{ "operationType": "Create", "resourceBody": { "id": "1", "session_id": "s1" } }]);
    assert_eq!(seen.body, body);
}

#[tokio::test]
async fn a_query_reads_all_pages_and_sees_what_the_client_wrote() {
    let fake = Fake::new();
    let container = fake.history_table();
    for id in ["1", "2", "3", "4", "5"] {
        container.batch(&"s1".into(), &one(id)).await.unwrap();
    }
    fake.set_page(2);
    let scope = Scope::Partition("s1".into());
    let query = Query::new("SELECT c.id FROM c WHERE c.session_id = @id", scope).with("@id", "s1");
    let found = container.query(&query).await.unwrap();
    assert_eq!(found.len(), 5);
    let queries = fake.queries();
    assert_eq!(queries.len(), 3);
    assert_eq!(queries[0].header("content-type"), "application/query+json");
    assert_eq!(queries[0].header("x-ms-session-token"), "0:-1#5");
    assert_eq!(queries[2].header("x-ms-continuation"), "4");
}

#[tokio::test]
async fn a_query_over_everything_starts_again_when_a_part_moves() {
    let fake = Fake::new();
    let container = fake.history_table();
    for session in ["a", "b", "c", "d"] {
        fake.put(
            "history",
            json!({ "id": "1", "session_id": session, "source_id": "x" }),
        );
    }
    let query = Query::new(
        "SELECT c.session_id FROM c WHERE c.source_id = @s",
        Scope::All,
    );
    let query = query.with("@s", "x");
    assert_eq!(container.query(&query).await.unwrap().len(), 4);
    fake.trouble(
        Seen::is_query,
        Trouble::Status(410, vec![("x-ms-substatus", "1002")]),
    );
    assert_eq!(container.query(&query).await.unwrap().len(), 4);
    let reads = fake
        .seen()
        .iter()
        .filter(|seen| seen.path.ends_with("pkranges"))
        .count();
    assert_eq!(reads, 2);
}

#[tokio::test(start_paused = true)]
async fn repeats_only_what_cannot_harm() {
    let fake = Fake::new();
    let container = fake.history_table();
    let key: PartitionKey = "s1".into();
    // It never arrived: again.
    fake.trouble(Seen::is_batch, Trouble::NoConnection);
    container.batch(&key, &one("1")).await.unwrap();
    // Nobody knows: the caller decides.
    for trouble in [
        Trouble::LostAnswer,
        Trouble::Status(500, vec![]),
        Trouble::Silence,
    ] {
        fake.trouble(Seen::is_batch, trouble);
        let error = container.batch(&key, &one("2")).await.unwrap_err();
        assert_eq!(error.kind(), CosmosErrorKind::Unclear);
    }
    assert_eq!(fake.batches().len(), 5);
    // A read has no effect: again.
    let query = Query::new(
        "SELECT c.id FROM c WHERE c.session_id = @s",
        Scope::Partition(key),
    );
    let query = query.with("@s", "s1");
    fake.trouble(Seen::is_query, Trouble::LostAnswer);
    fake.trouble(Seen::is_query, Trouble::Silence);
    fake.trouble(
        Seen::is_query,
        Trouble::Status(404, vec![("x-ms-substatus", "1002")]),
    );
    assert_eq!(container.query(&query).await.unwrap().len(), 2);
    // It ends at some time.
    for _ in 0..20 {
        fake.trouble(Seen::is_query, Trouble::Status(429, vec![]));
    }
    let start = tokio::time::Instant::now();
    let error = container.query(&query).await.unwrap_err();
    assert_eq!(error.kind(), CosmosErrorKind::Busy);
    assert!(start.elapsed() <= Duration::from_secs(30));
}

#[tokio::test]
async fn a_failed_batch_names_the_operation() {
    let fake = Fake::new();
    let container = fake.history_table();
    let key: PartitionKey = "s1".into();
    container.batch(&key, &one("1")).await.unwrap();
    let mut operations = one("2").to_vec();
    operations.push(Operation::Read {
        id: "1".into(),
        if_match: Some("\"old\"".into()),
    });
    let error = container.batch(&key, &operations).await.unwrap_err();
    assert_eq!(error.kind(), CosmosErrorKind::Changed);
    assert_eq!(error.operation(), Some(1));
    assert_eq!(fake.documents("history").len(), 1);
}

#[tokio::test]
async fn creates_a_container_one_time() {
    let fake = Fake::new();
    let builder = CosmosHistory::builder()
        .client(fake.client())
        .database("db1");
    let store = builder.container("history").build().unwrap();
    let session = Session::with_id("s1");
    // The first try fails, and the failure is not kept.
    fake.trouble(|seen| seen.method == "GET", Trouble::Status(403, vec![]));
    store.load(&session).await.unwrap_err();
    let (one, two) = tokio::join!(store.load(&session), store.load(&session));
    one.unwrap();
    two.unwrap();
    store.load(&session).await.unwrap();
    assert_eq!(fake.creations().len(), 1);

    // Somebody else creates it at the same time.
    let faster = Trouble::Before(Box::new(|fake| {
        fake.table("other", &["/id"]);
    }));
    fake.trouble(|seen| seen.path.ends_with("/colls"), faster);
    let spec = ContainerSpec::new("other", &["/id"]);
    fake.client().create_container("db1", &spec).await.unwrap();
}

#[tokio::test]
async fn never_creates_a_database_and_can_leave_containers_alone() {
    let fake = Fake::new();
    let session = Session::with_id("s1");
    let builder = || {
        CosmosHistory::builder()
            .client(fake.client())
            .container("history")
    };
    let store = builder().database("missing").build().unwrap();
    store.load(&session).await.unwrap_err();
    assert_eq!(fake.databases(), ["db1"]);

    fake.forget();
    let store = builder()
        .database("db1")
        .create_container(false)
        .build()
        .unwrap();
    store.load(&session).await.unwrap_err();
    assert!(fake.seen().iter().all(Seen::is_query));
}

#[test]
fn secrets_and_names_do_not_leak() {
    let credential = Credential::key("c2VjcmV0").unwrap();
    assert_eq!(format!("{credential:?}"), "Credential::Key");
    let error = Credential::key("not base64!").unwrap_err();
    assert!(!format!("{error:?}").contains('!'));
    let builder = CosmosHistory::builder().environment(Environment::empty());
    let builder = builder.endpoint("https://a.invalid").credential(credential);
    let error = builder.database("..").container("c").build().unwrap_err();
    assert!(error.message().contains("name of the database"), "{error}");
    let client = RestClient::over(Fake::new());
    client.container("db", "a/b").err().unwrap();
}
