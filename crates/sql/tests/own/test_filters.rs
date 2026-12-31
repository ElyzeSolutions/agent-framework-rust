use agent_framework_sql::testing::FakeDatabase;
use agent_framework_sql::{SqlValue, Statement, translate};
use agent_framework_types::ErrorKind;
use agent_framework_vectors::conformance::check_translation;
use agent_framework_vectors::{Filter, List};
use serde_json::json;

use crate::plain::{Plain, notes};

/// The condition as the database gets it, without the values of the page.
async fn condition(filter: Filter) -> (String, Vec<SqlValue>) {
    let database = FakeDatabase::default();
    notes(&database)
        .list(List::new().filter(filter))
        .await
        .unwrap();
    let Statement { text, mut values } = database.last();
    values.truncate(values.len() - 2);
    let (_, text) = text.split_once(" WHERE ").unwrap();
    let (text, _) = text.split_once(" ORDER BY ").unwrap();
    (text.to_owned(), values)
}

#[test]
fn no_value_gets_into_the_text() {
    check_translation(|condition| Ok(translate(&Plain, condition)?.text))
        .unwrap()
        .assert();
}

/// Each test of a value is false for a null and never null itself, so that `NOT` gives the records without a value.
#[tokio::test]
async fn a_null_never_makes_a_condition_unknown() {
    let text = "t.\"text\"";
    let there = format!("({text} IS NOT NULL AND {text}");
    let cases = [
        (Filter::eq("text", "a"), format!("{there} = $1)")),
        (Filter::ne("text", "a"), format!("(NOT ({there} = $1)))")),
        (Filter::gt("text", "a"), format!("{there} > $1)")),
        (!Filter::lt("text", "a"), format!("(NOT ({there} < $1)))")),
        (
            Filter::between("text", "a", "b"),
            format!("({there} >= $1) AND {there} <= $2))"),
        ),
        (
            Filter::is_in("text", ["a", "b"]),
            format!("({text} IS NOT NULL AND ({there} = $1) OR {there} = $2)))"),
        ),
        (
            Filter::not_in("text", ["a"]),
            format!("({text} IS NOT NULL AND (NOT ({there} = $1))))"),
        ),
        (
            Filter::starts_with("text", "a"),
            format!("{there} LIKE $1 ESCAPE '!')"),
        ),
        (Filter::is_null("text"), format!("{text} IS NULL")),
        (Filter::is_not_null("text"), format!("{text} IS NOT NULL")),
    ];
    for (filter, expected) in cases {
        let name = format!("{filter:?}");
        assert_eq!(condition(filter).await.0, expected, "{name}");
    }
}

#[tokio::test]
async fn an_empty_list_has_a_meaning() {
    let none = Vec::<String>::new;
    let (text, _) = condition(Filter::is_in("text", none())).await;
    assert_eq!(text, "(t.\"text\" IS NOT NULL AND (FALSE))");
    let (text, _) = condition(Filter::not_in("text", none())).await;
    assert_eq!(text, "(t.\"text\" IS NOT NULL AND (NOT (FALSE)))");
}

#[tokio::test]
async fn a_pattern_stands_only_for_itself() {
    let (_, values) = condition(Filter::contains_text("text", "50%_a!b")).await;
    assert_eq!(values, ["%50!%!_a!!b%"]);
}

/// A cast would change the question.
#[tokio::test]
async fn numbers_are_compared_without_rounding() {
    let size = "t.\"size\"";
    let cases = [
        (
            Filter::gt("size", 2.5),
            format!("({size} IS NOT NULL AND {size} > $1)"),
            Some(2),
        ),
        (
            Filter::lt("size", 2.5),
            format!("({size} IS NOT NULL AND {size} <= $1)"),
            Some(2),
        ),
        (Filter::eq("size", 2.5), "FALSE".to_owned(), None),
        (
            Filter::eq("size", 2.0),
            format!("({size} IS NOT NULL AND {size} = $1)"),
            Some(2),
        ),
        (
            Filter::lt("size", 1e300),
            format!("{size} IS NOT NULL"),
            None,
        ),
        (Filter::gt("size", u64::MAX), "FALSE".to_owned(), None),
    ];
    for (filter, expected, value) in cases {
        let name = format!("{filter:?}");
        let (text, values) = condition(filter).await;
        assert_eq!(text, expected, "{name}");
        let value: Vec<_> = value.map(SqlValue::Integer).into_iter().collect();
        assert_eq!(values, value, "{name}");
    }
}

#[tokio::test]
async fn a_list_of_dates_is_not_compared_as_json() {
    let database = FakeDatabase::default();
    let filter = Filter::contains("days", "2026-10-16");
    let error = notes(&database).list(List::new().filter(filter)).await;
    assert_eq!(error.unwrap_err().kind(), ErrorKind::Unsupported);
    assert_eq!(database.events(), Vec::new());
    let (text, values) = condition(Filter::contains_all("tags", ["a", "b"])).await;
    assert_eq!(
        text,
        "(t.\"tags\" IS NOT NULL AND (HAS(t.\"tags\", $1) AND HAS(t.\"tags\", $2)))"
    );
    assert_eq!(
        values,
        [SqlValue::Json(json!("a")), SqlValue::Json(json!("b"))]
    );
}

#[tokio::test]
async fn too_many_values_are_an_error_and_not_a_wrong_query() {
    let database = FakeDatabase::default();
    let many: Vec<_> = (0..60).map(|number| number.to_string()).collect();
    let list = List::new().filter(Filter::is_in("text", many));
    let error = notes(&database).list(list).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("at most 50 bound parameters"));
    assert_eq!(database.events(), Vec::new());
}

#[test]
fn a_log_sees_no_value() {
    let statement = Statement::new("SELECT $1").value("a name");
    let text = format!("{statement:?}");
    assert!(!text.contains("a name"), "{text}");
}
