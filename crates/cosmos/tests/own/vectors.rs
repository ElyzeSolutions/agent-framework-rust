//! The store of vectors: the contract of all stores, and containers with several parts.

use agent_framework_core::embedding::{EmbeddingClient, EmbeddingOptions, Embeddings};
use agent_framework_core::types::{Content, ErrorKind, Message, Result};
use agent_framework_core::{BoxFuture, HistoryStore, Session};
use agent_framework_cosmos::{CosmosSettings, CosmosStore};
use agent_framework_vectors::conformance::Suite;
use agent_framework_vectors::providers::VectorHistory;
use agent_framework_vectors::{Field, Filter, GetOptions, List, Order};
use serde_json::{Value, json};

use crate::support::vectors::{
    collection, find, keep, keys, open, record, store, two_vectors, vector, write,
};
use crate::support::{Fake, Seen, Trouble};

/// Azure Cosmos DB has a full-text index, but this store has no search that uses it, so it refuses the field.
fn fitting(field: Field) -> Field {
    match field.ty() {
        Some(ty) if field.is_full_text_indexed() => Field::data(field.name(), ty.clone())
            .stored_as(field.storage_name())
            .indexed(),
        _ => field,
    }
}

fn suite() -> Suite {
    let order = "Azure Cosmos DB orders by one field, and null comes first when the smallest value comes first.";
    Suite::new().adapt(fitting).skip("list_order", order)
}

#[tokio::test]
async fn the_store_follows_the_contract() {
    for (parts, page) in [(1, usize::MAX), (3, 2)] {
        let fake = Fake::new();
        fake.set_parts(parts);
        fake.set_page(page);
        let report = suite().run(&store(&fake)).await;
        println!("{report}");
        report.assert();
    }
}

/// The emulator is not enough: on 31 December 2026 it refused each index of vectors but `diskANN`.
#[tokio::test]
#[ignore = "needs an account of Azure Cosmos DB with vector search in the variables AZURE_COSMOS_ENDPOINT, AZURE_COSMOS_DATABASE_NAME and AZURE_COSMOS_KEY"]
async fn a_real_account_follows_the_contract() {
    let store = CosmosStore::connect(&CosmosSettings::from_environment().unwrap()).unwrap();
    let report = suite().run(&store).await;
    println!("{report}");
    report.assert();
}

#[tokio::test]
async fn the_parts_of_a_container_give_one_page() {
    let (fake, table) = collection().await;
    fake.set_parts(4);
    let records: Vec<_> = (0..20_u8)
        .map(|count| {
            let vector = [1.0, f64::from(count), 0.0];
            record(
                &format!("r{count:02}"),
                json!({ "count": count, "vector": vector }),
            )
        })
        .collect();
    write(&table, &records).await;
    for (order, expected) in [
        (Order::Ascending, ["r03", "r04", "r05"]),
        (Order::Descending, ["r16", "r15", "r14"]),
    ] {
        let list = List::new().order_by("count", order).skip(3).top(3);
        assert_eq!(keys(&table.list(list).await.unwrap()), expected);
    }
    let search = vector().filter(Filter::gte("count", 5)).skip(1).top(3);
    let found = find(&table, search).await.unwrap();
    let found: Vec<_> = found.into_iter().map(|found| found.record).collect();
    assert_eq!(keys(&found), ["r06", "r07", "r08"]);
    let seen = fake.queries().pop().unwrap();
    assert!(!seen.body.to_string().contains("@skip"));
}

/// A new container with the old name counts its writes from the beginning.
#[tokio::test]
async fn a_new_container_does_not_get_the_tokens_of_the_old_one() {
    let (fake, table) = collection().await;
    write(&table, &[record("a", json!({}))]).await;
    table.ensure_deleted().await.unwrap();
    fake.forget();
    table.ensure_exists().await.unwrap();
    table.list(List::new()).await.unwrap();
    for seen in fake.seen() {
        assert_eq!(seen.header("x-ms-session-token"), "", "{}", seen.path);
    }
}

/// Each vector field has its own metric, and a field without a vector stays null.
#[tokio::test]
async fn a_record_can_leave_a_vector_out() {
    let fake = Fake::new();
    let table = open(&store(&fake), two_vectors(|field| field)).unwrap();
    table.ensure_exists().await.unwrap();
    let half = record("half", json!({ "vector": null, "other_vector": [1, 2, 3] }));
    let full = record("full", json!({ "other_vector": [1, 2, 4] }));
    write(&table, &[half.clone(), full]).await;
    assert_eq!(fake.documents("items")[0]["embedding"], Value::Null);
    let options = GetOptions::new().include_vectors();
    let found = table.get_with(["half"], &options).await.unwrap();
    assert_eq!(found, [half]);
    assert_eq!(find(&table, vector()).await.unwrap().len(), 1);
    let search = vector().vector_field("other_vector");
    let found = find(&table, search).await.unwrap();
    assert_eq!(found[0].record["key"], "half");
    // A service that gives a row without a score for such a record.
    let answer = json!({ "Documents": [{ "record": { "id": "half" } }] });
    fake.trouble(Seen::is_query, Trouble::Answer(answer));
    assert_eq!(find(&table, vector()).await.unwrap().len(), 0);
}

/// After a failure the next call looks again. A missing container is not the same as a missing record.
#[tokio::test]
async fn a_missing_container_is_an_error() {
    let fake = Fake::new();
    let table = open(&store(&fake), crate::support::vectors::definition()).unwrap();
    for _ in 0..2 {
        let error = table.get(["a"]).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Integration);
    }
    table.ensure_exists().await.unwrap();
    write(&table, &[record("a", json!({}))]).await;
    // Another program deletes it. This store has checked it already.
    fake.delete_table("items");
    let written = table.upsert_with(&[record("b", json!({}))], &keep()).await;
    for result in [
        table.get(["a"]).await.map(drop),
        table.delete(["a"]).await,
        table.list(List::new()).await.map(drop),
        written.map(drop),
    ] {
        assert_eq!(result.unwrap_err().kind(), ErrorKind::Integration);
    }
}

/// The document comes from another program. Nothing of it makes the store panic, and its other fields stay out.
#[tokio::test]
async fn a_strange_document_does_not_break_the_store() {
    let (fake, table) = collection().await;
    let mut document = json!({ "id": "a", "content": "x", "secret": "of another program" });
    document["embedding"] = json!(["no", "numbers"]);
    fake.put("items", document);
    let found = table.get(["a"]).await;
    let text = format!("{found:?}");
    assert!(!text.contains("of another program"), "{text}");
    let options = GetOptions::new().include_vectors();
    let error = table.get_with(["a"], &options).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
}

#[tokio::test]
async fn a_value_must_not_be_too_deep() {
    let (fake, table) = collection().await;
    let deep = (0..150).fold(json!(1), |inside, _| json!([inside]));
    let records = [record("deep", json!({ "tags": deep }))];
    let error = table.upsert_with(&records, &keep()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("depth"), "{error}");
    assert_eq!(fake.seen().len(), 0);
}

/// The program must know that the key is wrong, and not that the service is broken.
#[tokio::test]
async fn a_refused_login_has_its_own_kind() {
    let (fake, table) = collection().await;
    for (status, kind) in [
        (401, ErrorKind::IntegrationInvalidAuth),
        (403, ErrorKind::IntegrationInvalidAuth),
        (400, ErrorKind::Integration),
    ] {
        fake.trouble(|_| true, Trouble::Status(status, Vec::new()));
        let written = table.upsert_with(&[record("b", json!({}))], &keep()).await;
        assert_eq!(written.unwrap_err().kind(), kind);
        fake.trouble(|_| true, Trouble::Status(status, Vec::new()));
        assert_eq!(table.get(["a"]).await.unwrap_err().kind(), kind);
    }
}

struct OneVector;

impl EmbeddingClient for OneVector {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        _options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        let vectors = vec![vec![1.0_f32, 0.0]; inputs.len()];
        Box::pin(async move { Ok(vectors.into_iter().collect()) })
    }
}

/// The time of a message has more digits than the service keeps. A wrong time would mix the messages, so nothing is stored.
#[tokio::test]
async fn a_history_of_vectors_does_not_store_wrong_times() {
    let fake = Fake::new();
    let store = store(&fake);
    // The service takes no container without a vector, so the history cannot even open one.
    let error = VectorHistory::builder(&store, "desk").build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let history = VectorHistory::builder(&store, "desk").collection("messages");
    let history = history.embedder(OneVector, EmbeddingOptions::new().dimensions(2));
    let history = history.build().unwrap();
    let session = Session::with_id("one");
    let error = history.save(&session, &[Message::user("hello")]).await;
    assert_eq!(error.unwrap_err().kind(), ErrorKind::InvalidValue);
    assert_eq!(history.messages(&session).await.unwrap(), []);
}
