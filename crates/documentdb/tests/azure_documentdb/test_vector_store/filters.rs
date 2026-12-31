//! Filters in the query language.

use agent_framework_types::{Error, ErrorKind};
use agent_framework_vectors::{Filter, List};
use mongodb::bson::{Bson, Document, doc};
use serde_json::json;

use crate::fixtures::{collection, last};

/// The filter that a list sends.
async fn sent(filter: Filter) -> Document {
    let (fake, table) = collection().await;
    table.list(List::new().filter(filter)).await.unwrap();
    let command = last(&fake, "find");
    command.get_document("filter").unwrap().clone()
}

async fn refused(filter: Filter) -> Error {
    let (fake, table) = collection().await;
    let answer = table.list(List::new().filter(filter)).await;
    assert_eq!(fake.seen().len(), 0);
    answer.unwrap_err()
}

fn never() -> Document {
    doc! { "_id": { "$exists": false } }
}

fn not_null(name: &str) -> Vec<Document> {
    vec![
        doc! { name: { "$exists": true } },
        doc! { name: { "$ne": null } },
    ]
}

/// A list with a null in it also fits `{"$eq": null}`. So the tests for null look at the items too.
fn list_not_null(name: &str) -> Document {
    let has_null = doc! { name: { "$elemMatch": { "$eq": null } } };
    let test = doc! { "$or": [{ name: { "$ne": null } }, has_null] };
    doc! { "$and": [{ name: { "$exists": true } }, test] }
}

/// Python adds a test against null to the tests of items. It hides each list with a null in it, so it is not here.
#[tokio::test]
async fn test_filter_compilation_uses_mongo_wire_operators() {
    let exists = |name: &str| doc! { name: { "$exists": true } };
    let mut none_of = not_null("number");
    none_of.push(doc! { "number": { "$nin": [1_i64, 2_i64] } });
    for (filter, expected) in [
        (
            Filter::eq("category", "database"),
            doc! { "category": { "$eq": "database" } },
        ),
        (
            Filter::ne("category", "database"),
            doc! { "$and": [exists("category"), { "category": { "$ne": "database" } }] },
        ),
        (
            Filter::is_null("category"),
            doc! { "$and": [exists("category"), { "category": { "$eq": null } }] },
        ),
        (
            Filter::is_not_null("category"),
            doc! { "$and": not_null("category") },
        ),
        (Filter::exists("category"), exists("category")),
        (
            Filter::between("number", 1, 3),
            doc! { "number": { "$gte": 1_i64, "$lte": 3_i64 } },
        ),
        (
            Filter::not_in("number", json!([1, 2])),
            doc! { "$and": none_of },
        ),
        (
            Filter::contains("tags", "azure"),
            doc! { "tags": { "$in": ["azure"] } },
        ),
        (
            Filter::contains_all("tags", json!(["azure", 1])),
            doc! { "tags": { "$all": ["azure", 1_i64] } },
        ),
    ] {
        assert_eq!(sent(filter.clone()).await, expected, "{filter:?}");
    }
}

#[tokio::test]
async fn test_filter_groups_and_values_remain_bson_documents() {
    let payload = "'; drop collection documents; --";
    let filter = Filter::eq("category", payload).and(!Filter::eq("flag", false));
    let expected = doc! {
        "$and": [
            { "category": { "$eq": payload } },
            { "$nor": [{ "flag": { "$eq": false } }] },
        ]
    };
    assert_eq!(sent(filter).await, expected);
}

#[tokio::test]
async fn test_filter_bson_size_is_checked_before_io() {
    let text = "x".repeat(16 * 1024 * 1024);
    let error = refused(Filter::eq("category", text)).await;
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(
        error.to_string().contains("filters cannot exceed"),
        "{error}"
    );
}

#[tokio::test]
async fn test_unsupported_filters_fail_before_io() {
    for filter in [
        Filter::eq("text", "not-indexed"),
        Filter::is_null("embedding"),
        Filter::eq("category.nested", "x"),
        Filter::contains_text("category", "x"),
        Filter::starts_with("category", "x"),
        Filter::new("category", "azure_documentdb.regex", "^x"),
        Filter::contains("tags", json!(["nested"])),
        Filter::is_in("tags", json!([["azure"]])),
        Filter::gt("flag", true),
        // The service compares the order of the names too.
        Filter::eq("tags", json!([{ "a": 1 }])),
    ] {
        let kind = refused(filter.clone()).await.kind();
        assert_eq!(kind, ErrorKind::Unsupported, "{filter:?}");
    }
}

#[tokio::test]
async fn test_empty_membership_semantics() {
    let none = || json!([]);
    assert_eq!(sent(Filter::is_in("number", none())).await, never());
    let not_in = sent(Filter::not_in("number", none())).await;
    assert_eq!(not_in, doc! { "$and": not_null("number") });
    assert_eq!(sent(Filter::contains_any("tags", none())).await, never());
    let all = sent(Filter::contains_all("tags", none())).await;
    assert_eq!(all, list_not_null("tags"));
}

#[tokio::test]
async fn test_membership_never_matches_null_operands() {
    let one_of = |values| Filter::is_in("category", values);
    let expected = doc! { "category": { "$in": ["database"] } };
    assert_eq!(sent(one_of(json!([null, "database"]))).await, expected);
    assert_eq!(sent(one_of(json!([null]))).await, never());
    let none_of = |values| Filter::not_in("category", values);
    let mut expected = not_null("category");
    expected.push(doc! { "category": { "$nin": ["database"] } });
    let not_in = sent(none_of(json!([null, "database"]))).await;
    assert_eq!(not_in, doc! { "$and": expected });
    let not_in = sent(none_of(json!([null]))).await;
    assert_eq!(not_in, doc! { "$and": not_null("category") });
}

#[tokio::test]
async fn test_filter_type_mismatches_preserve_bool_number_distinction() {
    assert_eq!(sent(Filter::eq("number", true)).await, never());
    assert_eq!(sent(Filter::eq("flag", 1)).await, never());
    let exists = doc! { "number": { "$exists": true } };
    assert_eq!(sent(Filter::ne("number", true)).await, exists);
}

#[tokio::test]
async fn test_filter_compiler_calls_are_isolated() {
    let (fake, table) = collection().await;
    for number in [1_i64, 2] {
        let list = List::new().filter(Filter::eq("number", number));
        table.list(list).await.unwrap();
        let command = last(&fake, "find");
        let expected = doc! { "number": { "$eq": Bson::Int64(number) } };
        assert_eq!(*command.get_document("filter").unwrap(), expected);
    }
}
