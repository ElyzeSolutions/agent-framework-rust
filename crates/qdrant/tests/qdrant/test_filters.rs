//! `test_filters.py`: filters in the form of Qdrant.

use agent_framework_types::{ErrorKind, Result};
use agent_framework_vectors::{Filter, List};
use serde_json::{Value, json};

use crate::support::{prepared, result, unused};

/// The filter that a list sends.
async fn sent(filter: Filter) -> Value {
    let (service, table) = prepared(vec![result(json!({ "points": [] }))]);
    table.list(List::new().filter(filter)).await.unwrap();
    service.seen()[0].body["filter"].clone()
}

async fn refused(filter: Filter) -> ErrorKind {
    let (service, table) = unused();
    let answer: Result<_> = table.list(List::new().filter(filter)).await;
    assert!(service.seen().is_empty());
    answer.unwrap_err().kind()
}

#[tokio::test]
async fn test_group_and_negation_translation() {
    let filter = !Filter::any([
        Filter::eq("text", "x' OR true"),
        Filter::eq("integer", i64::MAX),
    ]);
    let expected = json!({
        "must": [{
            "must_not": [{
                "should": [
                    {"key": "body", "match": {"value": "x' OR true"}},
                    {"key": "integer", "match": {"value": i64::MAX}},
                ],
            }],
        }],
    });
    assert_eq!(sent(filter).await, expected);
}

#[tokio::test]
async fn test_reject_literal_text_and_unknown_namespaces() {
    for operator in [
        "starts_with",
        "ends_with",
        "contains_text",
        "qdrant.text",
        "redis.tag",
    ] {
        let filter = Filter::new("text", operator, "literal*_%'");
        assert_eq!(refused(filter).await, ErrorKind::Unsupported, "{operator}");
    }
}

#[tokio::test]
async fn test_reject_non_equivalent_operations() {
    for filter in [
        Filter::eq("tags", json!(["one"])),
        Filter::ne("tags", json!(["one"])),
        Filter::contains("text", "one"),
        Filter::gt("text", "a"),
        Filter::contains_any("tags", json!([null])),
        Filter::exists("embedding"),
        Filter::gt("id", 3),
    ] {
        let kind = refused(filter.clone()).await;
        assert_eq!(kind, ErrorKind::Unsupported, "{filter:?}");
    }
}

/// A JSON number is never bigger than a 64 bit float, so the last value is the biggest one.
#[tokio::test]
async fn test_reject_unsafe_numeric_range() {
    for value in [
        json!(1_i64 << 53),
        json!(-(1_i64 << 53)),
        json!(f64::INFINITY),
        json!(true),
        json!(f64::MAX),
    ] {
        let kind = refused(Filter::gt("integer", value.clone())).await;
        let is_right = matches!(kind, ErrorKind::InvalidValue | ErrorKind::InvalidType);
        assert!(is_right, "{value}: {kind:?}");
    }
}

#[tokio::test]
async fn test_numeric_equality_preserves_bool_distinction() {
    let never = json!({ "must": [{ "has_id": [] }] });
    assert_eq!(sent(Filter::eq("integer", true)).await, never);
    let one = json!({ "must": [{ "key": "integer", "match": { "value": 1 } }] });
    assert_eq!(sent(Filter::eq("integer", 1.0)).await, one);
}

#[tokio::test]
async fn test_integer_key_filter_operand_semantics() {
    let two = 2.0_f64;
    for (value, expected) in [
        (json!(1), json!([1])),
        (json!(1.0), json!([1])),
        (json!(true), json!([])),
        (json!(false), json!([])),
        (json!(1.5), json!([])),
        (json!(-1), json!([])),
        (json!("1"), json!([])),
        (json!((1_u64 << 53) + 1), json!([(1_u64 << 53) + 1])),
        (json!(1_u64 << 63), json!([1_u64 << 63])),
        (json!(two.powi(63)), json!([1_u64 << 63])),
        (json!(u64::MAX), json!([u64::MAX])),
        (json!(two.powi(64)), json!([])),
        (json!(f64::MAX), json!([])),
    ] {
        let list = json!([value, true, null, "invalid"]);
        let ids = json!({ "has_id": expected });
        for (filter, is_not) in [
            (Filter::eq("id", value.clone()), false),
            (Filter::ne("id", value.clone()), true),
            (Filter::is_in("id", list.clone()), false),
            (Filter::not_in("id", list), true),
        ] {
            let condition = if is_not {
                json!({ "must_not": [ids] })
            } else {
                ids.clone()
            };
            let sent = sent(filter.clone()).await;
            assert_eq!(sent, json!({ "must": [condition] }), "{filter:?}");
        }
    }
}
