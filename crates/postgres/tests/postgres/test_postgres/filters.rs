//! Filters and orders as text.

use agent_framework_sql::testing::FakeDatabase;
use agent_framework_sql::{SqlValue, Statement};
use agent_framework_types::{Error, ErrorKind};
use agent_framework_vectors::{Filter, List, Order, Search};
use serde_json::{Value, json};

use crate::conftest::{Shape, documents};

/// The condition of a statement, and its values without the ones of the page.
async fn try_condition(filter: Filter) -> Result<(String, Vec<SqlValue>), Error> {
    let database = FakeDatabase::default();
    let documents = documents(&database, Shape::default());
    documents.list(List::new().filter(filter)).await?;
    let Statement { text, mut values } = database.last();
    values.truncate(values.len() - 2);
    let (_, text) = text.split_once(" WHERE ").unwrap();
    let (text, _) = text.split_once(" ORDER BY ").unwrap();
    Ok((text.to_owned(), values))
}

async fn condition(filter: Filter) -> (String, Vec<SqlValue>) {
    try_condition(filter).await.unwrap()
}

#[tokio::test]
async fn test_filter_values_are_bound() {
    let payload = "'; DROP TABLE documents; --%_!";
    let (text, values) = condition(Filter::contains_text("text", payload)).await;
    assert!(!text.contains(payload));
    assert!(text.contains("\"body \"\"text\"\"\""));
    assert!(text.contains("$1::text") && text.contains("ESCAPE '!'"));
    assert_eq!(values, ["%'; DROP TABLE documents; --!%!_!!%"]);
}

#[tokio::test]
async fn test_scalar_operators_parameterized() {
    let field = "number";
    for (filter, expected) in [
        (Filter::eq(field, 7), &[7][..]),
        (Filter::ne(field, 7), &[7]),
        (Filter::gt(field, 7), &[7]),
        (Filter::gte(field, 7), &[7]),
        (Filter::lt(field, 7), &[7]),
        (Filter::lte(field, 7), &[7]),
        (Filter::between(field, 1, 2), &[1, 2]),
        (Filter::is_in(field, [1, 2]), &[1, 2]),
        (Filter::not_in(field, [1, 2]), &[1, 2]),
    ] {
        let (text, values) = condition(filter).await;
        assert!(text.contains("$1::int8"), "{text}");
        let expected: Vec<_> = expected.iter().copied().map(SqlValue::Integer).collect();
        assert_eq!(values, expected);
    }
}

#[tokio::test]
async fn test_type_mismatched_equality_is_not_coerced() {
    for (field, value) in [
        ("number", json!(true)),
        ("flag", json!(1)),
        ("flag", json!("true")),
        ("number", json!("1")),
    ] {
        let equal = condition(Filter::eq(field, value.clone())).await;
        assert_eq!(equal, ("FALSE".to_owned(), vec![]), "{field} {value}");
        let other = condition(Filter::ne(field, value.clone())).await;
        assert_eq!(
            other,
            ("(NOT (FALSE))".to_owned(), vec![]),
            "{field} {value}"
        );
    }
}

#[tokio::test]
async fn test_null_and_negative_predicates_are_two_valued() {
    assert!(
        condition(Filter::is_null("text"))
            .await
            .0
            .ends_with("IS NULL")
    );
    assert_eq!(condition(Filter::exists("text")).await.0, "TRUE");
    assert!(
        condition(Filter::is_not_null("text"))
            .await
            .0
            .ends_with("IS NOT NULL")
    );
    let (text, _) = condition(!Filter::gt("number", 3)).await;
    assert_eq!(
        text,
        "(NOT ((t.\"number\" IS NOT NULL AND t.\"number\" > $1::int8)))"
    );
    let (text, _) = condition(Filter::not_in("number", [json!(1), Value::Null])).await;
    assert!(text.contains("IS NOT NULL AND") && text.contains("IS NULL"));
}

#[tokio::test]
async fn test_empty_membership() {
    let none = Vec::<Value>::new;
    for (filter, expected) in [
        (Filter::is_in("number", none()), "FALSE"),
        (Filter::not_in("number", none()), "NOT (FALSE)"),
        (Filter::contains_any("tags", none()), "FALSE"),
        (Filter::contains_all("tags", none()), "TRUE"),
    ] {
        let (text, values) = condition(filter).await;
        assert!(text.contains(expected) && !text.contains('$'), "{text}");
        assert_eq!(values, Vec::<SqlValue>::new());
    }
}

#[tokio::test]
async fn test_nested_groups_and_array_membership() {
    let inner = Filter::contains_all("tags", [Value::Null, json!(2)]).or(Filter::is_null("text"));
    let (text, values) = condition(Filter::contains("tags", true).and(inner)).await;
    for part in ["jsonb_array_elements", " AND ", " OR "] {
        assert!(text.contains(part), "{text}");
    }
    let expected = [json!(true), Value::Null, json!(2)];
    assert_eq!(values, expected.map(SqlValue::Json));
}

#[tokio::test]
async fn test_filter_compiler_preserves_parameter_order_and_isolates_calls() {
    let database = FakeDatabase::default();
    let documents = documents(&database, Shape::default());
    let filter =
        Filter::eq("id", "one").and(Filter::between("number", 2, 3).or(Filter::eq("text", "last")));
    documents.list(List::new().filter(filter)).await.unwrap();
    let first = database.last();
    let place = |text: &str| first.text.find(text).unwrap();
    assert!(place("$1::text") < place("$2::int8"));
    assert!(place("$2::int8") < place("$3::int8") && place("$3::int8") < place("$4::text"));
    let values: [SqlValue; 6] = [
        "one".into(),
        2.into(),
        3.into(),
        "last".into(),
        10.into(),
        0.into(),
    ];
    assert_eq!(first.values, values);

    let filter = Filter::eq("number", 4);
    documents.list(List::new().filter(filter)).await.unwrap();
    assert_eq!(database.last().values, [4, 10, 0].map(SqlValue::Integer));

    let unknown = Filter::eq("id", "partial").and(Filter::eq("unknown", 5));
    let error = documents.list(List::new().filter(unknown)).await;
    assert!(error.unwrap_err().to_string().contains("unknown"));
    let filter = Filter::eq("id", "after-error");
    documents.list(List::new().filter(filter)).await.unwrap();
    assert_eq!(database.last().values[0], "after-error");
}

#[tokio::test]
async fn test_unsupported_filters_fail() {
    use ErrorKind::{InvalidType, InvalidValue, Unsupported};
    for (filter, kind) in [
        (Filter::eq("text.nested", 1), Unsupported),
        (Filter::eq("unknown", 1), InvalidValue),
        (Filter::is_null("embedding"), Unsupported),
        (Filter::new("text", "postgres.raw", "anything"), Unsupported),
        (Filter::starts_with("number", "1"), InvalidType),
        (Filter::contains("text", "x"), InvalidType),
        (Filter::gt("flag", 1), Unsupported),
        (Filter::gt("number", true), InvalidType),
    ] {
        let name = format!("{filter:?}");
        let error = try_condition(filter).await.unwrap_err();
        assert_eq!(error.kind(), kind, "{name}: {error}");
    }
}

#[tokio::test]
async fn test_order_names_and_directions_validated() {
    let database = FakeDatabase::default();
    let documents = documents(&database, Shape::default());
    let list = List::new().order_by("text", Order::Descending);
    documents.list(list).await.unwrap();
    let expected = "ORDER BY t.\"body \"\"text\"\"\" DESC NULLS LAST, t.\"record_id\" ASC";
    assert!(database.last().text.contains(expected));
    let list = List::new().order_by("tags", Order::Ascending);
    let error = documents.list(list).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
}

#[tokio::test]
async fn test_get_and_search_share_filter_preparation() {
    let filter = Filter::gt("number", 3).and(Filter::contains("tags", "x"));
    let database = FakeDatabase::default();
    let documents = documents(&database, Shape::default());
    documents
        .list(List::new().filter(filter.clone()))
        .await
        .unwrap();
    let list = database.last();
    let search = Search::vector(vec![1.0_f32, 0.0, 0.0]).filter(filter);
    let _ = documents.search(search).await.unwrap();
    let search = database.last();
    // The vector of a search is its first value.
    let renumber = |text: &str| text.replace("$2", "$1").replace("$3", "$2");
    let (_, condition) = list.text.split_once(" WHERE ").unwrap();
    let (condition, _) = condition.split_once(" ORDER BY ").unwrap();
    assert!(
        renumber(&search.text).contains(condition),
        "{}",
        search.text
    );
    assert_eq!(search.values[1..3], list.values[..2]);
}
