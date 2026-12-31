use agent_framework_sql::SqlValue;
use agent_framework_sql::testing::{Event, FakeDatabase};
use agent_framework_types::ErrorKind;
use agent_framework_vectors::{Filter, GetOptions, List, Order, Search, Vector};
use serde_json::json;

use crate::plain::notes;

fn row(id: i64) -> Vec<SqlValue> {
    vec![
        SqlValue::Integer(id),
        "a".into(),
        SqlValue::Null,
        SqlValue::Float(2.0),
        SqlValue::Integer(1),
        SqlValue::Text("[\"x\"]".to_owned()),
        SqlValue::Json(json!([])),
    ]
}

#[tokio::test]
async fn records_come_in_the_order_of_the_keys() {
    let database = FakeDatabase::with_rows(vec![row(1), row(5), row(3)]);
    let records = notes(&database).get([5_i64, 9, 1, 3]).await.unwrap();
    let ids: Vec<_> = records.iter().map(|record| record["id"].clone()).collect();
    assert_eq!(ids, [5, 1, 3]);
    assert_eq!(
        records[0],
        json!({"id": 5, "text": "a", "size": null, "part": 2.0, "ready": true, "tags": ["x"],
               "days": []})
    );
    let sizes: Vec<_> = database
        .statements()
        .iter()
        .map(|one| one.values.len())
        .collect();
    assert_eq!(sizes, [3, 1]);
}

#[tokio::test]
async fn a_vector_comes_only_when_the_caller_wants_it() {
    let mut full = row(1);
    full.push(SqlValue::Vector(Vector::F32(vec![1.0, 0.5])));
    let database = FakeDatabase::with_rows(vec![full]);
    let options = GetOptions::new().include_vectors();
    let records = notes(&database).get_with([1_i64], &options).await.unwrap();
    assert_eq!(records[0]["vector"], json!([1.0, 0.5]));
    assert!(database.last().text.contains("t.\"vector\""));
    database.clear();
    // The row has now one value too many.
    let error = notes(&database).get([1_i64]).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert!(!database.last().text.contains("vector"));
}

#[tokio::test]
async fn an_answer_with_a_wrong_type_is_an_error() {
    let mut wrong = row(1);
    wrong[1] = SqlValue::Integer(3);
    let database = FakeDatabase::with_rows(vec![wrong]);
    let error = notes(&database).get([1_i64]).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
}

/// The key at the end makes the order the same each time, so that pages never repeat a record.
#[tokio::test]
async fn a_list_has_one_order() {
    let database = FakeDatabase::default();
    let list = List::new()
        .top(5)
        .skip(10)
        .order_by("size", Order::Descending)
        .order_by("size", Order::Ascending);
    notes(&database).list(list).await.unwrap();
    let last = database.last();
    let end = "WHERE TRUE ORDER BY t.\"size\" DESC NULLS LAST, t.\"id\" ASC LIMIT $1 OFFSET $2";
    assert!(last.text.ends_with(end), "{}", last.text);
    assert_eq!(last.values, [5, 10].map(SqlValue::Integer));
    assert_eq!(database.events(), [Event::Query(last)]);
}

#[tokio::test]
async fn a_search_filters_before_it_counts() {
    let mut found = row(1);
    found.push(SqlValue::Float(0.25));
    let database = FakeDatabase::with_rows(vec![found]);
    let search = Search::vector(vec![1.0_f32, 0.0])
        .filter(Filter::eq("size", 1).or(Filter::eq("size", 2)))
        .score_threshold(0.5);
    let results = notes(&database).search(search).await.unwrap();
    let results = results.collect().await.unwrap();
    assert_eq!(results[0].score, Some(0.25));
    let last = database.last();
    let distance = "DISTANCE(t.\"vector\", $1)";
    let end = format!(
        "FROM \"notes\" t WHERE t.\"vector\" IS NOT NULL AND (((t.\"size\" IS NOT NULL AND t.\"size\" = $2) \
         OR (t.\"size\" IS NOT NULL AND t.\"size\" = $3))) AND {distance} < 'inf' AND {distance} <= $4 \
         ORDER BY {distance} ASC, t.\"id\" ASC LIMIT $5 OFFSET $6"
    );
    assert!(last.text.ends_with(&end), "{}", last.text);
    assert_eq!(last.values.len(), 6);
}

#[tokio::test]
async fn a_distance_that_is_no_number_is_an_error() {
    for distance in [SqlValue::Null, SqlValue::Float(f64::NAN), "1".into()] {
        let mut found = row(1);
        found.push(distance);
        let database = FakeDatabase::with_rows(vec![found]);
        let search = Search::vector(vec![1.0_f32, 0.0]);
        let error = notes(&database).search(search).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    }
}
