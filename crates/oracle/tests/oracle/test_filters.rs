use agent_framework_sql::testing::FakeDatabase;
use agent_framework_sql::{SqlValue, Statement};
use agent_framework_types::ErrorKind::{InvalidType, InvalidValue, Unsupported};
use agent_framework_types::Result;
use agent_framework_vectors::{Collection, FieldType, Filter, List, Order};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::conftest::{Fields, documents, key, open, text};

type Condition = (String, Vec<SqlValue>);

/// The condition of a list, and its values without the ones of the page.
async fn try_condition(fields: Fields, filter: Filter) -> Result<Condition> {
    let database = FakeDatabase::default();
    let list = List::new().filter(filter);
    fields.open(&database).list(list).await?;
    let Statement { text, mut values } = database.last();
    values.truncate(values.len() - 2);
    let (_, text) = text.split_once(" WHERE ").unwrap();
    let (text, _) = text.split_once(" ORDER BY ").unwrap();
    Ok((text.to_owned(), values))
}

async fn condition(filter: Filter) -> Condition {
    try_condition(Fields::default(), filter).await.unwrap()
}

fn never() -> Condition {
    ("1=0".to_owned(), vec![])
}

fn always() -> Condition {
    ("(NOT (1=0))".to_owned(), vec![])
}

fn try_open(name: &str) -> Result<Collection<Value>> {
    let store = crate::conftest::store(&FakeDatabase::default());
    Collection::open(&store, name, Fields::default().definition())
}

/// The framework refuses the empty name before it asks the store.
#[test]
fn test_invalid_identifier_fails() {
    for name in ["", "a\0b", &"a".repeat(129), &"\u{e9}".repeat(65)] {
        let error = try_open(name).err().unwrap();
        assert_eq!(error.kind(), InvalidValue, "{error}");
    }
}

#[tokio::test]
async fn test_identifiers_quote_each_name_and_escape_double_quotes() {
    let wide = "\u{e9}".repeat(64);
    for (name, quoted) in [
        (
            "t\"; DROP TABLE users; --",
            "\"t\"\"; DROP TABLE users; --\"",
        ),
        ("SCHEMA.TABLE", "\"SCHEMA.TABLE\""),
        (&wide, &format!("\"{wide}\"")),
    ] {
        let database = FakeDatabase::default();
        let items = open(&database, Fields::default().definition().named(name));
        items.ensure_deleted().await.unwrap();
        let expected = format!("DROP TABLE IF EXISTS {quoted} PURGE");
        assert_eq!(database.last().text, expected);
    }
}

#[tokio::test]
async fn test_text_patterns_escape_literals_and_bind_values() {
    let value = "%_!'; DROP TABLE AF_DOCUMENTS; --";
    let (text, values) = condition(Filter::contains_text("text", value)).await;
    assert!(!text.contains("DROP TABLE"));
    assert!(
        text.contains("t.\"body text\" LIKE :1 ESCAPE '!'"),
        "{text}"
    );
    assert_eq!(values, ["%!%!_!!'; DROP TABLE AF!_DOCUMENTS; --%"]);
}

#[tokio::test]
async fn test_oracle_empty_string_is_rejected_instead_of_becoming_null() {
    let empty = Filter::eq("text", "");
    let error = try_condition(Fields::default(), empty).await.unwrap_err();
    assert!(error.to_string().contains("empty string"), "{error}");
}

#[tokio::test]
async fn test_null_and_exists_predicates() {
    for (filter, expected) in [
        (Filter::is_null("number"), "t.\"number\" IS NULL"),
        (Filter::is_not_null("number"), "t.\"number\" IS NOT NULL"),
        (Filter::exists("number"), "1=1"),
    ] {
        assert_eq!(condition(filter).await, (expected.to_owned(), vec![]));
    }
}

#[tokio::test]
async fn test_numeric_equality_does_not_coerce_invalid_values() {
    for value in [json!(true), json!("1"), json!([]), json!({})] {
        assert_eq!(
            condition(Filter::eq("number", value.clone())).await,
            never()
        );
        assert_eq!(condition(Filter::ne("number", value)).await, always());
    }
}

/// A number here is one of JSON, so it is an integer or a float. The ones that Python has only as a `Decimal` cannot come.
#[tokio::test]
async fn test_decimal_equality_uses_exact_numeric_comparison() {
    for (field, value, expected) in [
        ("number", json!(2), Some(SqlValue::Integer(2))),
        ("number", json!(2.0), Some(SqlValue::Integer(2))),
        ("number", json!(i64::MAX), Some(SqlValue::Integer(i64::MAX))),
        ("number", json!(2.5), None),
        ("number", json!(1_u64 << 63), None),
        ("text", json!(0.5), Some(SqlValue::Float(0.5))),
        ("text", json!(2), Some(SqlValue::Float(2.0))),
        ("text", json!((1_u64 << 53) + 1), None),
    ] {
        let floats = || Fields {
            text: text(FieldType::Float),
            ..Fields::default()
        };
        let equal = try_condition(floats(), Filter::eq(field, value.clone()));
        let (equal, other) = (
            equal.await,
            try_condition(floats(), Filter::ne(field, value)).await,
        );
        let (equal, other) = (equal.unwrap(), other.unwrap());
        let Some(expected) = expected else {
            assert_eq!((equal, other), (never(), always()));
            continue;
        };
        let column = if field == "text" { "body text" } else { field };
        let question = format!("t.\"{column}\" = :1");
        assert!(equal.0.contains(&question) && other.0.contains(&question));
        assert_eq!(equal.1, other.1);
        assert_eq!(other.1, [expected]);
    }
}

#[tokio::test]
async fn test_decimal_membership_and_nonfinite_values() {
    let (text, values) = condition(Filter::is_in("number", [2.0, 2.5])).await;
    assert!(text.contains("t.\"number\" = :1"), "{text}");
    assert_eq!(values, [SqlValue::Integer(2)]);
    let (text, values) = condition(Filter::not_in("number", [2.5])).await;
    assert_eq!(text, "(t.\"number\" IS NOT NULL AND (NOT (1=0)))");
    assert_eq!(values, Vec::<SqlValue>::new());
    let strange = Filter::eq("number", f64::NAN);
    let error = try_condition(Fields::default(), strange).await.unwrap_err();
    assert!(error.to_string().contains("finite"), "{error}");
}

#[tokio::test]
async fn test_valid_uuid_filter_values_remain_bound() {
    let valid = Uuid::from_u128(2);
    let fields = Fields {
        key: key(FieldType::Uuid),
        ..Fields::default()
    };
    let filter = Filter::is_in("id", [valid]);
    let (text, values) = try_condition(fields, filter).await.unwrap();
    assert!(text.contains("t.\"doc\"\"id\" = :1"), "{text}");
    assert_eq!(values, [valid.to_string().as_str()]);
}

#[tokio::test]
async fn test_boolean_equality_does_not_coerce_numbers() {
    let (text, values) = condition(Filter::eq("flag", true)).await;
    assert!(text.contains("t.\"flag\" = :1"), "{text}");
    assert_eq!(values, [SqlValue::Integer(1)]);
    assert_eq!(condition(Filter::eq("flag", 1)).await, never());
}

#[tokio::test]
async fn test_membership_has_portable_null_and_empty_semantics() {
    let none = Vec::<Value>::new;
    let some = || vec![json!(true), json!(2), Value::Null];
    for (filter, expected, count) in [
        (Filter::is_in("number", none()), "1=0", 0),
        (Filter::not_in("number", none()), "(NOT (1=0))", 0),
        (Filter::is_in("number", some()), "IS NOT NULL", 1),
        (Filter::not_in("number", some()), "IS NOT NULL", 1),
    ] {
        let (text, values) = condition(filter).await;
        assert!(text.contains(expected), "{text}");
        assert_eq!(values, vec![SqlValue::Integer(2); count]);
    }
}

#[tokio::test]
async fn test_groups_preserve_parameter_order_and_do_not_leak_state() {
    let either = Filter::between("number", 2, 3).or(Filter::eq("text", "last"));
    let (text, values) = condition(Filter::eq("id", "first").and(either)).await;
    let place = |name: &str| text.find(name).unwrap();
    assert!(place("\"doc\"\"id\"") < place("\"number\""));
    assert!(place("\"number\"") < place("\"body text\""));
    let expected: [SqlValue; 4] = ["first".into(), 2.into(), 3.into(), "last".into()];
    assert_eq!(values, expected);
    let (text, values) = condition(Filter::eq("id", "new")).await;
    assert!(text.contains(":1") && !text.contains(":2"), "{text}");
    assert_eq!(values, ["new"]);
}

#[tokio::test]
async fn test_unsupported_filters_fail_explicitly() {
    for (filter, kind) in [
        (Filter::eq("text.name", "x"), Unsupported),
        (Filter::eq("unknown", "x"), InvalidValue),
        (Filter::is_null("embedding"), Unsupported),
        (Filter::new("text", "oracle.raw", "x"), Unsupported),
        (Filter::contains("text", "x"), Unsupported),
        (Filter::gt("text", "x"), Unsupported),
        (Filter::gt("number", true), InvalidType),
        (
            Filter::between("number", json!(1), Value::Null),
            InvalidType,
        ),
        (Filter::gt("number", 1.5), Unsupported),
    ] {
        let name = format!("{filter:?}");
        let error = try_condition(Fields::default(), filter).await.unwrap_err();
        assert_eq!(error.kind(), kind, "{name}: {error}");
    }
}

/// The direction is a type here, so no text can come in its place.
#[tokio::test]
async fn test_ordering_is_quoted_and_direction_is_checked() {
    let database = FakeDatabase::default();
    let documents = documents(&database);
    let list = |field: &str| List::new().order_by(field, Order::Descending);
    documents.list(list("text")).await.unwrap();
    let text = database.last().text;
    let expected = " ORDER BY t.\"body text\" DESC NULLS LAST, t.\"doc\"\"id\" ASC";
    assert!(text.contains(expected), "{text}");
    database.clear();
    let error = documents.list(list("embedding")).await.unwrap_err();
    assert_eq!(error.kind(), Unsupported);
    assert_eq!(database.events(), Vec::new());
}

/// A filter is a value here. Nobody can change it while a list uses it, and a copy does not change the first one.
#[tokio::test]
async fn test_filter_values_are_snapshot_before_translation() {
    let mut value = "original".to_owned();
    let filter = Filter::eq("text", value.clone());
    value.replace_range(.., "changed");
    let changed = filter.clone().and(Filter::eq("text", value));
    assert_eq!(condition(filter).await.1, ["original"]);
    assert_eq!(condition(changed).await.1, ["original", "changed"]);
}
