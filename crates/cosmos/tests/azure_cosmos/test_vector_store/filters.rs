//! Filters in the query language of the service.

use agent_framework_core::types::ErrorKind;
use agent_framework_vectors::{Filter, List, Operator};
use serde_json::{Value, json};

use crate::support::Fake;
use crate::support::vectors::{Table, collection, last, values};

/// The condition of the query for a filter, and its values.
async fn translated(fake: &Fake, table: &Table, filter: Filter) -> (String, Vec<Value>) {
    table.list(List::new().filter(filter)).await.unwrap();
    let seen = last(fake);
    let (_, rest) = seen.query().split_once(" WHERE ").unwrap();
    let clause = rest.strip_suffix(" OFFSET @skip LIMIT @top").unwrap();
    let mut values = values(&seen);
    values.truncate(values.len() - 2);
    (clause.to_owned(), values)
}

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "it is one table of cases")]
async fn test_filter_translation_matches_portable_semantics() {
    let (fake, table) = collection().await;
    let none = || Value::Array(Vec::new());
    let is_set = |name: &str| format!(r#"IS_DEFINED(c["{name}"]) AND NOT IS_NULL(c["{name}"])"#);
    let (text, count) = (is_set("content"), is_set("count"));
    for (filter, clause, values) in [
        (
            Filter::exists("optional"),
            r#"IS_DEFINED(c["optional"])"#.to_owned(),
            vec![],
        ),
        (
            Filter::is_null("optional"),
            r#"(IS_DEFINED(c["optional"]) AND IS_NULL(c["optional"]))"#.to_owned(),
            vec![],
        ),
        (
            Filter::is_not_null("optional"),
            format!("({})", is_set("optional")),
            vec![],
        ),
        (
            Filter::eq("text", "O'Reilly"),
            format!(r#"({text} AND c["content"] = @filter_0)"#),
            vec![json!("O'Reilly")],
        ),
        (
            !Filter::eq("optional", "value"),
            format!(
                r#"(NOT ({} AND c["optional"] = @filter_0))"#,
                is_set("optional")
            ),
            vec![json!("value")],
        ),
        (
            Filter::ne("text", "x"),
            r#"(IS_DEFINED(c["content"]) AND (IS_NULL(c["content"]) OR c["content"] != @filter_0))"#
                .to_owned(),
            vec![json!("x")],
        ),
        (Filter::eq("count", true), "false".to_owned(), vec![]),
        (
            Filter::ne("count", true),
            r#"IS_DEFINED(c["count"])"#.to_owned(),
            vec![],
        ),
        (
            Filter::eq("count", 2.0),
            format!(r#"({count} AND c["count"] = @filter_0)"#),
            vec![json!(2.0)],
        ),
        (
            Filter::ne("count", 2.0),
            r#"(IS_DEFINED(c["count"]) AND (IS_NULL(c["count"]) OR c["count"] != @filter_0))"#
                .to_owned(),
            vec![json!(2.0)],
        ),
        (
            Filter::gt("count", 1.5),
            format!(r#"({count} AND c["count"] > @filter_0)"#),
            vec![json!(1.5)],
        ),
        (
            Filter::gt("count", 1),
            format!(r#"({count} AND c["count"] > @filter_0)"#),
            vec![json!(1)],
        ),
        (
            Filter::between("count", 1, 3),
            format!(r#"({count} AND c["count"] >= @filter_0 AND c["count"] <= @filter_1)"#),
            vec![json!(1), json!(3)],
        ),
        (
            Filter::is_in("text", ["a", "b"]),
            format!(r#"({text} AND ARRAY_CONTAINS(@filter_0, c["content"]))"#),
            vec![json!(["a", "b"])],
        ),
        (Filter::is_in("text", none()), "false".to_owned(), vec![]),
        (Filter::not_in("text", none()), format!("({text})"), vec![]),
        (
            Filter::contains("tags", "a"),
            r#"(IS_ARRAY(c["tags"]) AND (ARRAY_CONTAINS(c["tags"], @filter_0)))"#.to_owned(),
            vec![json!("a")],
        ),
        (
            Filter::contains_any("tags", none()),
            "false".to_owned(),
            vec![],
        ),
        (
            Filter::contains_all("tags", none()),
            r#"IS_ARRAY(c["tags"])"#.to_owned(),
            vec![],
        ),
        (
            Filter::contains_all("tags", ["a", "b"]),
            r#"(IS_ARRAY(c["tags"]) AND (ARRAY_CONTAINS(c["tags"], @filter_0) AND ARRAY_CONTAINS(c["tags"], @filter_1)))"#
                .to_owned(),
            vec![json!("a"), json!("b")],
        ),
        (
            Filter::contains_any("tags", json!([null])),
            r#"(IS_ARRAY(c["tags"]) AND (ARRAY_CONTAINS(c["tags"], @filter_0)))"#.to_owned(),
            vec![json!(null)],
        ),
        (
            Filter::is_in("text", json!([null, "a"])),
            format!(r#"({text} AND ARRAY_CONTAINS(@filter_0, c["content"]))"#),
            vec![json!([null, "a"])],
        ),
        (
            Filter::starts_with("text", "he"),
            r#"(IS_STRING(c["content"]) AND STARTSWITH(c["content"], @filter_0))"#.to_owned(),
            vec![json!("he")],
        ),
        (
            Filter::ends_with("text", "lo"),
            r#"(IS_STRING(c["content"]) AND ENDSWITH(c["content"], @filter_0))"#.to_owned(),
            vec![json!("lo")],
        ),
        (
            Filter::contains_text("text", "ell"),
            r#"(IS_STRING(c["content"]) AND CONTAINS(c["content"], @filter_0))"#.to_owned(),
            vec![json!("ell")],
        ),
    ] {
        assert_eq!(translated(&fake, &table, filter).await, (clause, values));
    }
}

#[tokio::test]
async fn test_filter_groups_and_rejections() {
    let (fake, table) = collection().await;
    let filter = Filter::all([Filter::gte("count", 1), !Filter::eq("active", false)]);
    let expected = concat!(
        r#"((IS_DEFINED(c["count"]) AND NOT IS_NULL(c["count"]) AND c["count"] >= @filter_0) "#,
        r#"AND (NOT (IS_DEFINED(c["active"]) AND NOT IS_NULL(c["active"]) AND c["active"] = @filter_1)))"#,
    );
    let (clause, values) = translated(&fake, &table, filter).await;
    assert_eq!(clause, expected);
    assert_eq!(values, [json!(1), json!(false)]);
    fake.forget();
    let own = Operator::Provider("provider.unknown".to_owned());
    for filter in [
        Filter::eq("tags", json!({ "a": 1 })),
        Filter::is_in("text", json!([["nested"]])),
        Filter::eq("vector", 1),
        Filter::eq("text.child", "x"),
        Filter::new("text", own, "x"),
        Filter::gt("active", true),
    ] {
        let list = List::new().filter(filter.clone());
        let error = table.list(list).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported, "{filter:?}: {error}");
    }
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn test_get_rejects_unsupported_filter_before_io() {
    let (fake, table) = collection().await;
    let list = List::new().filter(Filter::eq("text.child", "x"));
    let error = table.list(list).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(error.message().contains("nested"), "{error}");
    assert_eq!(fake.seen().len(), 0);
}
