//! Filters for dates, UUIDs, decimal numbers and lengths of time.
//!
//! Python compares objects. In Rust such a value is a text, and the type of the field says how to read it.

use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, Filter, InMemoryStore, Operator,
};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{collection_of, listed, query, scored, write_json};
use crate::support::{assert_error, object};

const CREATED: &str = "2026-10-16T01:00:00Z";
const TOKEN: &str = "00000000-0000-0000-0000-000000000001";

fn fields() -> [Field; 9] {
    [
        Field::data("created", FieldType::DateTime),
        Field::data("day", FieldType::Date),
        Field::data("token", FieldType::Uuid),
        Field::data("amount", FieldType::Decimal),
        Field::data("span", FieldType::Duration),
        Field::data("label", FieldType::Text),
        Field::data("count", FieldType::Integer),
        Field::data("flag", FieldType::Bool),
        Field::vector("vector", 2),
    ]
}

/// The record of most tests, with changes.
fn record(changes: Value) -> Value {
    let mut record = object(json!({
        "id": "one",
        "created": CREATED,
        "day": "2026-10-16",
        "token": TOKEN,
        "amount": "1.5",
        "span": "PT2H",
        "label": "featured",
        "count": 5,
        "flag": true,
        "vector": [1.0, 0.0],
    }));
    record.extend(object(changes));
    record.into()
}

async fn with(records: impl IntoIterator<Item = Value>) -> Collection<JsonMap> {
    let collection = collection_of(fields()).await;
    write_json(&collection, records).await;
    collection
}

async fn scalar_collection() -> Collection<JsonMap> {
    with([record(json!({}))]).await
}

async fn ids(collection: &Collection<JsonMap>, filter: Filter) -> Vec<String> {
    let text = format!("{filter:?}");
    let ids = listed(collection, filter).await;
    ids.unwrap_or_else(|error| panic!("{text}: {error}"))
}

#[tokio::test]
async fn test_in_memory_filter_matches_a_native_scalar_against_the_stored_value() {
    let collection = scalar_collection().await;
    let token: Uuid = TOKEN.parse().unwrap();
    for filter in [
        Filter::eq("created", CREATED),
        Filter::eq("day", "2026-10-16"),
        Filter::eq("token", token),
        // The same number, written in another way.
        Filter::eq("amount", "1.50"),
        Filter::eq("span", "PT120M"),
    ] {
        assert_eq!(ids(&collection, filter).await, ["one"]);
    }
}

#[tokio::test]
async fn test_in_memory_filter_still_matches_the_scalars_it_stored_unchanged() {
    let collection = scalar_collection().await;
    for filter in [
        Filter::eq("label", "featured"),
        Filter::eq("count", 5),
        Filter::eq("flag", true),
    ] {
        assert_eq!(ids(&collection, filter).await, ["one"]);
    }
}

#[tokio::test]
async fn test_in_memory_vector_search_matches_a_native_scalar_filter() {
    let collection = scalar_collection().await;
    let search = query().filter(Filter::eq("created", CREATED)).top(10);
    let found = scored(&collection, search).await.unwrap();
    assert_eq!(found[0].0, "one");
}

#[tokio::test]
async fn test_in_memory_ordered_filter_compares_a_native_scalar() {
    let collection = scalar_collection().await;
    let found = ids(&collection, Filter::gte("created", CREATED)).await;
    assert_eq!(found, ["one"]);
}

/// In New York one hour comes twice on this day: first with the offset of the summer, then with the one of the winter.
const SUMMER: &str = "2026-11-01T01:30:00-04:00";
const WINTER: &str = "2026-11-01T01:30:00-05:00";

async fn repeated_hour() -> Collection<JsonMap> {
    with([
        record(json!({"id": "fold", "created": WINTER})),
        record(json!({"id": "fold0", "created": SUMMER})),
        record(json!({"id": "after", "created": "2026-11-01T03:30:00-05:00"})),
    ])
    .await
}

#[tokio::test]
async fn test_in_memory_repeated_hour_matches_by_instant_through_get() {
    let collection = repeated_hour().await;
    assert_eq!(
        ids(&collection, Filter::eq("created", WINTER)).await,
        ["fold"]
    );
    assert_eq!(
        ids(&collection, Filter::ne("created", WINTER)).await,
        ["fold0", "after"]
    );
    let member = Filter::is_in("created", [WINTER]);
    assert_eq!(ids(&collection, member).await, ["fold"]);
}

#[tokio::test]
async fn test_in_memory_repeated_hour_matches_the_earlier_fold_through_get() {
    let collection = repeated_hour().await;
    for filter in [
        Filter::eq("created", SUMMER),
        Filter::is_in("created", [SUMMER]),
    ] {
        assert_eq!(ids(&collection, filter).await, ["fold0"]);
    }
}

#[tokio::test]
async fn test_in_memory_repeated_hour_matches_a_utc_equivalent_operand() {
    let collection = repeated_hour().await;
    let filter = Filter::eq("created", "2026-11-01T06:30:00Z");
    assert_eq!(ids(&collection, filter).await, ["fold"]);
}

#[tokio::test]
async fn test_in_memory_repeated_hour_matches_by_instant_through_search() {
    let collection = repeated_hour().await;
    let search = query().filter(Filter::eq("created", WINTER)).top(10);
    let found = scored(&collection, search).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, "fold");
}

/// The amounts and the times of these two sort the other way round as a text.
async fn amounts() -> Collection<JsonMap> {
    with([
        record(json!({"id": "two", "created": "2026-10-16T23:00:00+02:00", "amount": "2"})),
        record(json!({"id": "ten", "created": "2026-10-17T01:00:00Z", "amount": "10"})),
    ])
    .await
}

#[tokio::test]
async fn test_in_memory_ordered_filter_compares_decimals_numerically() {
    let collection = amounts().await;
    let found = ids(&collection, Filter::gte("amount", "10")).await;
    assert_eq!(found, ["ten"]);
}

#[tokio::test]
async fn test_in_memory_filter_does_not_match_a_different_native_scalar() {
    let collection = scalar_collection().await;
    let filter = Filter::eq("created", "2025-01-01T00:00:00Z");
    assert_eq!(ids(&collection, filter).await, [""; 0]);
}

#[tokio::test]
async fn test_in_memory_filter_does_not_match_a_different_decimal() {
    let collection = amounts().await;
    let found = ids(&collection, Filter::eq("amount", "2")).await;
    assert_eq!(found, ["two"]);
}

#[tokio::test]
async fn test_in_memory_filter_matches_the_same_instant_written_in_another_offset() {
    let collection = scalar_collection().await;
    let filter = Filter::eq("created", "2026-10-16T03:00:00+02:00");
    assert_eq!(ids(&collection, filter).await, ["one"]);
}

#[tokio::test]
async fn test_in_memory_ordered_filter_compares_timestamps_written_in_another_offset() {
    let collection = amounts().await;
    let filter = Filter::gte("created", "2026-10-16T22:00:00Z");
    assert_eq!(ids(&collection, filter).await, ["ten"]);
}

/// A text is the normal form of these types in Rust. So a wrong operand is a text of another type, or a number.
#[tokio::test]
async fn test_in_memory_filter_rejects_an_operand_of_another_type() {
    let collection = scalar_collection().await;
    for filter in [
        Filter::eq("created", "2026-10-16"),
        Filter::eq("day", "2026-10-16T00:00:00"),
        Filter::eq("amount", 1.5),
        Filter::eq("span", 7200),
        Filter::eq("token", 1),
    ] {
        let refused = listed(&collection, filter).await;
        assert_error(refused, ErrorKind::InvalidType, "cannot compare field");
    }
}

#[tokio::test]
async fn test_in_memory_numeric_operand_compares_exactly_with_a_native_numeric_field() {
    let collection = scalar_collection().await;
    for operator in [Operator::Eq, Operator::Gte, Operator::Lte] {
        let filter = Filter::new("count", operator, 5.0);
        assert_eq!(ids(&collection, filter).await, ["one"]);
    }
    // These two numbers are the same one as a 64 bit float.
    let big = with([record(json!({"count": 9_007_199_254_740_993_i64}))]).await;
    let near = Filter::eq("count", 9_007_199_254_740_992_i64);
    assert_eq!(ids(&big, near).await, [""; 0]);
}

#[tokio::test]
async fn test_in_memory_int_operand_compares_exactly_with_a_decimal_field() {
    let collection = amounts().await;
    let cases = [
        (Filter::eq("amount", 2), "two"),
        (Filter::gte("amount", 10), "ten"),
        (Filter::lte("amount", 2), "two"),
    ];
    for (filter, expected) in cases {
        assert_eq!(ids(&collection, filter).await, [expected]);
    }
}

#[tokio::test]
async fn test_in_memory_search_rejects_an_operand_of_another_type() {
    let collection = scalar_collection().await;
    let search = query().filter(Filter::eq("created", "2026-10-16")).top(10);
    let refused = scored(&collection, search).await;
    assert_error(refused, ErrorKind::InvalidType, "cannot compare field");
}

#[tokio::test]
async fn test_in_memory_filter_rejects_an_incompatible_operand_inside_a_collection() {
    let collection = scalar_collection().await;
    for filter in [
        Filter::is_in("created", [CREATED, "2026-10-16"]),
        Filter::between("created", CREATED, "2026-10-17"),
    ] {
        let refused = listed(&collection, filter).await;
        assert_error(refused, ErrorKind::InvalidType, "cannot compare field");
    }
}

#[tokio::test]
async fn test_in_memory_filter_rejects_an_incompatible_operand_inside_a_group() {
    let collection = scalar_collection().await;
    let filter = Filter::eq("label", "featured").and(Filter::eq("created", "2026-10-16"));
    let refused = listed(&collection, filter).await;
    assert_error(refused, ErrorKind::InvalidType, "cannot compare field");
}

#[tokio::test]
async fn test_in_memory_filter_still_matches_a_collection_of_native_scalars() {
    let collection = scalar_collection().await;
    let filter = Filter::is_in("created", [CREATED]);
    assert_eq!(ids(&collection, filter).await, ["one"]);
}

#[tokio::test]
async fn test_in_memory_filter_matches_a_utc_time_stored_with_a_z_suffix() {
    let collection = collection_of([
        Field::data("starts", FieldType::Time),
        Field::vector("vector", 2),
    ])
    .await;
    write_json(
        &collection,
        [json!({"id": "one", "starts": "12:30:00Z", "vector": null})],
    )
    .await;
    let filter = Filter::eq("starts", "12:30:00+00:00");
    assert_eq!(ids(&collection, filter).await, ["one"]);
}

#[tokio::test]
async fn test_in_memory_text_operator_compares_the_stored_scalar_string() {
    let collection = scalar_collection().await;
    let filter = Filter::starts_with("created", "2026-10-16T01");
    assert_eq!(ids(&collection, filter).await, ["one"]);
}

#[tokio::test]
async fn test_in_memory_group_mixes_a_text_operator_and_a_native_comparison() {
    let collection = amounts().await;
    let filter = Filter::starts_with("created", "2026-10-17")
        .and(Filter::gte("created", "2026-10-17T01:00:00Z"));
    assert_eq!(ids(&collection, filter).await, ["ten"]);
}

const LONG: &str = "P100000DT0.000001S";

async fn long_span(span: &str) -> Collection<JsonMap> {
    with([record(json!({"id": "long", "span": span}))]).await
}

#[tokio::test]
async fn test_in_memory_restores_a_large_duration_exactly() {
    let collection = long_span(LONG).await;
    assert_eq!(ids(&collection, Filter::eq("span", LONG)).await, ["long"]);
}

#[tokio::test]
async fn test_in_memory_distinguishes_durations_a_microsecond_apart() {
    let collection = long_span(LONG).await;
    let filter = Filter::eq("span", "P100000DT0.000002S");
    assert_eq!(ids(&collection, filter).await, [""; 0]);
}

#[tokio::test]
async fn test_in_memory_restores_the_largest_duration_exactly() {
    let largest = "P999999999DT23H59M59.999999S";
    let collection = long_span(largest).await;
    let found = ids(&collection, Filter::eq("span", largest)).await;
    assert_eq!(found, ["long"]);
}

#[tokio::test]
async fn test_in_memory_collection_field_still_matches_a_string_element_operand() {
    let collection = collection_of([
        Field::data("tags", FieldType::list_of(FieldType::Uuid)),
        Field::vector("vector", 2),
    ])
    .await;
    write_json(
        &collection,
        [json!({"id": "one", "tags": [TOKEN], "vector": null})],
    )
    .await;
    let token: Uuid = TOKEN.parse().unwrap();
    // Python refuses the second form.
    for filter in [
        Filter::contains("tags", TOKEN),
        Filter::contains("tags", token),
    ] {
        assert_eq!(ids(&collection, filter).await, ["one"]);
    }
}

async fn uuid_keys() -> Collection<JsonMap> {
    let fields = [
        Field::key("id", FieldType::Uuid),
        Field::data("name", FieldType::Text),
        Field::vector("vector", 2),
    ];
    let definition = Definition::new(fields).unwrap();
    let collection = Collection::open(&InMemoryStore::new(), "records", definition).unwrap();
    collection.ensure_exists().await.unwrap();
    write_json(
        &collection,
        [json!({"id": TOKEN, "name": "one", "vector": null})],
    )
    .await;
    collection
}

#[tokio::test]
async fn test_in_memory_uuid_key_field_accepts_a_canonical_string_operand() {
    let collection = uuid_keys().await;
    let filter = Filter::is_in("id", [TOKEN]);
    assert_eq!(ids(&collection, filter).await, [TOKEN]);
}

#[tokio::test]
async fn test_in_memory_uuid_key_field_matches_a_native_uuid_operand() {
    let collection = uuid_keys().await;
    let token: Uuid = TOKEN.parse().unwrap();
    assert_eq!(ids(&collection, Filter::eq("id", token)).await, [TOKEN]);
}

#[tokio::test]
async fn test_in_memory_uuid_key_field_rejects_a_non_canonical_string_operand() {
    let collection = uuid_keys().await;
    let refused = listed(&collection, Filter::is_in("id", ["not-a-uuid"])).await;
    assert_error(refused, ErrorKind::InvalidType, "cannot compare field");
}

#[tokio::test]
async fn test_in_memory_uuid_key_text_operators_keep_the_canonical_string() {
    let collection = uuid_keys().await;
    for filter in [
        Filter::starts_with("id", TOKEN),
        Filter::ends_with("id", TOKEN),
        Filter::contains_text("id", TOKEN),
    ] {
        assert_eq!(ids(&collection, filter).await, [TOKEN]);
    }
}
