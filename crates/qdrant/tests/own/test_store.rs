//! What the store does in addition to Python.

use agent_framework_types::ErrorKind;
use agent_framework_vectors::testing::{Answer, FakeService};
use agent_framework_vectors::{
    Definition, Field, FieldType, Filter, GetOptions, List, Metric, Order, Search, UpsertOptions,
};
use serde_json::json;

use crate::support::server::Server;
use crate::support::{definition, find, ids, map, open, prepared, record, records, result, write};

#[tokio::test]
async fn times_and_uuids_are_values_with_an_index() {
    let server = Server::new();
    let fields = [
        Field::key("id", FieldType::Integer),
        Field::data("at", FieldType::DateTime).indexed(),
        Field::data("owner", FieldType::Uuid).indexed(),
        Field::data("tags", FieldType::list_of(FieldType::Text)).indexed(),
    ];
    let table = open(&server.service, "test", Definition::new(fields).unwrap()).unwrap();
    table.ensure_exists().await.unwrap();
    let indexes = server.service.find("PUT", "/index").into_iter();
    let indexes: Vec<_> = indexes
        .map(|seen| seen.body["field_schema"].clone())
        .collect();
    assert_eq!(indexes, ["datetime", "uuid", "keyword"]);
    // The second call sees that they are there.
    table.ensure_exists().await.unwrap();
    assert_eq!(server.service.find("PUT", "/index").len(), 3);

    let owner = "7B0C1B6E-0000-4000-8000-000000000001";
    let make = |id: i64, at: &str| map(json!({"id": id, "at": at, "owner": owner, "tags": []}));
    let records = [
        make(1, "2026-01-01T12:00:00Z"),
        make(2, "2026-01-01T12:00:00+02:00"),
    ];
    write(&table, &records).await.unwrap();
    for (filter, expected) in [
        (Filter::lt("at", "2026-01-01T11:00:00Z"), json!([2])),
        (Filter::eq("at", "2026-01-01T13:00:00+01:00"), json!([1])),
        (Filter::eq("owner", owner), json!([1, 2])),
        (Filter::eq("owner", owner.to_lowercase()), json!([1, 2])),
        (Filter::ne("owner", owner), json!([])),
    ] {
        let found = table
            .list(List::new().filter(filter.clone()))
            .await
            .unwrap();
        assert_eq!(json!(ids(&found)), expected, "{filter:?}");
    }
}

#[tokio::test]
async fn a_list_in_the_order_of_the_keys_is_no_error() {
    let server = Server::new();
    let table = open(&server.service, "test", definition()).unwrap();
    table.ensure_exists().await.unwrap();
    write(&table, &records([3, 1, 2])).await.unwrap();
    let list = List::new().order_by("id", Order::Ascending);
    assert_eq!(ids(&table.list(list).await.unwrap()), [1, 2, 3]);
}

#[tokio::test]
async fn the_options_stand_at_their_places() {
    let done = result(json!({"status": "completed"}));
    let (service, table) = prepared(vec![done]);
    let options = UpsertOptions::keep_vectors()
        .provider_option("ordering", "strong")
        .provider_option("shard_key_selector", "eu")
        .provider_option("timeout", 5);
    table.upsert_with(&records([1]), &options).await.unwrap();
    let seen = service.seen().remove(0);
    assert_eq!(seen.param("ordering"), Some("strong"));
    assert_eq!(seen.param("timeout"), Some("5"));
    assert_eq!(seen.body["shard_key"], "eu");

    let (service, table) = prepared(vec![result(json!([]))]);
    let options = GetOptions::new().provider_option("consistency", "majority");
    table.get_with([1], &options).await.unwrap();
    assert_eq!(service.seen()[0].param("consistency"), Some("majority"));
}

/// The text of the server can hold data of a person. It is in the chain of causes only.
#[tokio::test]
async fn an_error_does_not_say_what_the_server_wrote() {
    let text = "bad value 'secret of a person'";
    let (_service, table) = prepared(vec![Answer::Json(400, json!({"status": {"error": text}}))]);
    let error = table.get([1]).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(!error.to_string().contains("secret of a person"), "{error}");
}

#[tokio::test]
async fn a_wrong_answer_is_an_error() {
    for body in [
        json!({}),
        json!({"result": {}}),
        json!({"result": [{"payload": {}}]}),
        json!({"result": [{"id": 1, "payload": {}, "vector": [1.0, 2.0]}]}),
    ] {
        let service = FakeService::in_order(vec![Answer::Json(200, body.clone())]);
        let table = open(&service, "test", definition()).unwrap();
        let error = table.get([1]).await.unwrap_err();
        assert_eq!(
            error.kind(),
            ErrorKind::IntegrationInvalidResponse,
            "{body}"
        );
    }
    // A match needs a score.
    let point = json!({"id": 1, "payload": {}});
    let (_service, table) = prepared(vec![result(json!({"points": [point]}))]);
    let error = find(&table, Search::vector([1.0, 0.0, 0.0]))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
}

/// A server that always gives the same page would keep the program busy forever.
#[tokio::test]
async fn a_page_that_comes_again_is_an_error() {
    let point = json!({"id": 1, "payload": {}});
    let page = result(json!({"points": [point], "next_page_offset": 1}));
    let (service, table) = prepared(vec![page]);
    let error = table.list(List::new().skip(50)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert_eq!(service.seen().len(), 2);
}

#[tokio::test]
async fn pages_in_a_circle_are_an_error() {
    let page = |next: u8| {
        let point = json!({"id": 1, "payload": {}});
        result(json!({"points": [point], "next_page_offset": next}))
    };
    let (service, table) = prepared([1, 2, 1, 2, 1, 2].map(page).to_vec());
    let error = table.list(List::new().skip(50)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert_eq!(service.seen().len(), 3);
}

/// Records of another program can have an empty payload field. The good ones come back.
#[tokio::test]
async fn a_record_without_a_vector_is_not_a_match() {
    let server = Server::new();
    let table = open(&server.service, "test", definition()).unwrap();
    table.ensure_exists().await.unwrap();
    let bare = record(1, json!({"embedding": null}));
    write(&table, &[bare, record(2, json!({}))]).await.unwrap();
    let found = find(&table, Search::vector([1.0, 0.0, 0.0])).await.unwrap();
    assert_eq!(found.len(), 1);
}

/// A name of a collection stands in the path. It must not get to another path.
#[test]
fn a_name_cannot_change_the_path() {
    for name in [
        "",
        ".",
        "..",
        "a/b",
        "a?b",
        "a\\b",
        "a\nb",
        &"a".repeat(256),
    ] {
        assert!(
            open(&FakeService::unused(), name, definition()).is_err(),
            "{name}"
        );
    }
    let name = uuid::Uuid::new_v4().to_string();
    open(&FakeService::unused(), &name, definition()).unwrap();
}

/// The server gives only what is better than its threshold. A program that takes a score as the next threshold must not lose that match.
#[tokio::test]
async fn a_match_as_good_as_the_threshold_counts() {
    for (metric, expected) in [
        (Metric::Default, vec![1]),
        (Metric::CosineSimilarity, vec![1]),
        (Metric::DotProduct, vec![3, 2]),
        (Metric::EuclideanDistance, vec![1, 2]),
        (Metric::Manhattan, vec![1, 2]),
    ] {
        let server = Server::new();
        let vector = Field::vector("v", 3).metric(metric.clone());
        let fields = [Field::key("id", FieldType::Integer), vector];
        let table = open(&server.service, "test", Definition::new(fields).unwrap()).unwrap();
        table.ensure_exists().await.unwrap();
        let values = [
            json!({"id": 1, "v": [1.1, 0.0, 0.0]}),
            json!({"id": 2, "v": [1.3, 0.1, 0.0]}),
            json!({"id": 3, "v": [1.7, 0.9, 0.0]}),
        ];
        write(&table, &values.map(map)).await.unwrap();
        let search = || Search::vector([1.0, 0.0, 0.0]);
        let all = find(&table, search()).await.unwrap();
        let last = all
            .iter()
            .position(|found| found.record["id"] == json!(expected.last().unwrap()));
        let score = all[last.unwrap()].score.unwrap();
        let found = find(&table, search().score_threshold(score)).await.unwrap();
        let ids: Vec<_> = found
            .iter()
            .map(|found| found.record["id"].as_i64().unwrap())
            .collect();
        assert_eq!(ids, expected, "{metric:?}");
    }
    // No number of 32 bits is so big. An endless one would be no threshold at all.
    let (service, table) = prepared(vec![result(json!({"points": []}))]);
    let search = Search::vector([1.0, 0.0, 0.0]).score_threshold(1e300);
    find(&table, search).await.unwrap();
    assert_eq!(service.seen()[0].body["score_threshold"], json!(f32::MAX));
}
