//! `test_filters.py`: filters of a list as an expression, and filters of a search.

use agent_framework_types::{Error, ErrorKind};
use agent_framework_vectors::{Definition, Field, FieldType, Filter, List, Search};
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{Bson, Document, doc};
use serde_json::json;

use crate::fixtures::{collection, last, object_id, opened, ready};

/// The filter that a list sends.
async fn sent(filter: Filter) -> Document {
    let (fake, table) = collection().await;
    table.list(List::new().filter(filter)).await.unwrap();
    let command = last(&fake, "find");
    command.get_document("filter").unwrap().clone()
}

/// The filter that a search sends.
async fn searched(filter: Filter) -> Result<Document, Error> {
    let (fake, table) = ready().await;
    let search = Search::vector([1.0_f32, 0.0, 0.0]).vector_field("embedding");
    let results = table.search(search.filter(filter)).await;
    if let Err(error) = results.map(drop) {
        assert_eq!(fake.seen().len(), 0);
        return Err(error);
    }
    let command = last(&fake, "aggregate");
    let stage = command.get_array("pipeline").unwrap()[0]
        .as_document()
        .unwrap();
    let search = stage.get_document("$vectorSearch").unwrap();
    Ok(search.get_document("filter").unwrap().clone())
}

async fn refused(filter: Filter) -> ErrorKind {
    let (fake, table) = collection().await;
    let answer = table.list(List::new().filter(filter)).await;
    assert_eq!(fake.seen().len(), 0);
    answer.unwrap_err().kind()
}

#[tokio::test]
async fn test_scalar_equality_uses_expr_type_and_existence_guards() {
    let expected = doc! {
        "$expr": {
            "$and": [
                { "$in": [{ "$type": "$integer" }, ["int", "long"]] },
                { "$eq": ["$integer", { "$literal": 1_i64 }] },
            ]
        }
    };
    assert_eq!(sent(Filter::eq("integer", 1.0)).await, expected);
    let never = doc! { "$expr": { "$literal": false } };
    assert_eq!(sent(Filter::eq("integer", true)).await, never);
}

#[tokio::test]
async fn test_null_missing_and_negation_are_distinct() {
    let exists = doc! { "$ne": [{ "$type": "$body" }, "missing"] };
    let null = doc! { "$expr": { "$and": [exists.clone(), { "$eq": ["$body", null] }] } };
    assert_eq!(sent(Filter::is_null("text")).await, null);
    let equal = doc! {
        "$and": [
            { "$eq": [{ "$type": "$body" }, "string"] },
            { "$eq": ["$body", { "$literal": "x" }] },
        ]
    };
    let other = doc! { "$expr": { "$and": [exists.clone(), { "$not": [equal] }] } };
    assert_eq!(sent(Filter::ne("text", "x")).await, other);
    let there = doc! { "$expr": exists };
    assert_eq!(sent(Filter::exists("text")).await, there);
}

#[tokio::test]
async fn test_list_whole_equality_and_membership_remain_separate() {
    let whole = doc! {
        "$expr": {
            "$and": [{ "$isArray": "$tags" }, { "$eq": ["$tags", { "$literal": ["one"] }] }]
        }
    };
    assert_eq!(sent(Filter::eq("tags", json!(["one"]))).await, whole);
    let is_one = doc! { "$in": ["$$item", { "$literal": ["one"] }] };
    let any = doc! { "$map": { "input": "$tags", "as": "item", "in": is_one } };
    let contains = doc! {
        "$expr": { "$cond": [{ "$isArray": "$tags" }, { "$anyElementTrue": any }, false] }
    };
    assert_eq!(sent(Filter::contains("tags", "one")).await, contains);
    let nothing: Vec<Bson> = Vec::new();
    let subset = doc! { "$setIsSubset": [{ "$literal": nothing }, "$tags"] };
    let all = doc! { "$expr": { "$cond": [{ "$isArray": "$tags" }, subset, false] } };
    assert_eq!(sent(Filter::contains_all("tags", json!([]))).await, all);
}

/// JSON has one kind of list, so a tuple cannot come here.
#[tokio::test]
async fn test_collection_filters_reject_lossy_operand_shapes() {
    for filter in [
        Filter::eq("tags", json!([{ "b": 2, "a": 1 }])),
        Filter::is_in("tags", json!([[{ "a": 1 }]])),
        Filter::contains("tags", json!({ "a": 1 })),
        Filter::contains_any("tags", json!([{ "a": 1 }])),
    ] {
        let kind = refused(filter.clone()).await;
        assert_eq!(kind, ErrorKind::Unsupported, "{filter:?}");
    }
}

#[tokio::test]
async fn test_in_not_in_ignore_null_and_incompatible_operands() {
    let guard = doc! { "$in": [{ "$type": "$integer" }, ["int", "long"]] };
    let one_of = doc! { "$in": ["$integer", { "$literal": [1_i64, 1_i64] }] };
    let expected = doc! { "$expr": { "$and": [guard.clone(), one_of] } };
    let values = json!([1, 1.0, true, null, "1"]);
    assert_eq!(sent(Filter::is_in("integer", values)).await, expected);
    let not_in = sent(Filter::not_in("integer", json!([]))).await;
    let parts = not_in.get_document("$expr").unwrap();
    let parts = parts.get_array("$and").unwrap();
    assert_eq!(parts[0], Bson::Document(guard));
}

/// Python ends the pattern with `$`, which also fits before a line break at the end of the text.
#[tokio::test]
async fn test_literal_text_uses_escaped_regex() {
    let literal = "^.*[x]$";
    for (filter, pattern) in [
        (Filter::starts_with("text", literal), r"^\^\.\*\[x\]\$"),
        (Filter::ends_with("text", literal), r"\^\.\*\[x\]\$\z"),
        (Filter::contains_text("text", literal), r"\^\.\*\[x\]\$"),
    ] {
        let sent = sent(filter).await;
        let parts = sent.get_document("$expr").unwrap();
        let test = parts.get_array("$cond").unwrap()[1].as_document().unwrap();
        let test = test.get_document("$regexMatch").unwrap();
        let Some(Bson::RegularExpression(regex)) = test.get("regex") else {
            panic!("the test needs a pattern");
        };
        assert_eq!(regex.pattern.as_str(), pattern);
    }
}

#[tokio::test]
async fn test_groups_preserve_whole_not_semantics() {
    let filter = !Filter::any([Filter::eq("text", "x"), Filter::gt("integer", 2)]);
    let sent = sent(filter).await;
    let not = sent.get_document("$expr").unwrap();
    let not = not.get_array("$not").unwrap()[0].as_document().unwrap();
    assert_eq!(not.get_array("$or").unwrap().len(), 2);
}

/// JSON has no infinity: there it is null, and a comparison with null is refused too.
#[tokio::test]
async fn test_invalid_query_numbers_fail_before_io() {
    for value in [json!(i64::MAX as u64 + 1), json!(-9.3e18), json!(1e300)] {
        let kind = refused(Filter::eq("integer", value.clone())).await;
        assert_eq!(kind, ErrorKind::InvalidValue, "{value}");
    }
    for value in [f64::INFINITY, f64::NAN] {
        let (fake, table) = collection().await;
        let filter = Filter::gt("integer", value);
        let answer = table.list(List::new().filter(filter)).await;
        assert!(answer.is_err(), "{value}");
        assert_eq!(fake.seen().len(), 0);
    }
}

#[tokio::test]
async fn test_vector_prefilter_rejects_non_equivalent_operations() {
    for filter in [
        Filter::eq("tags", json!(["one"])),
        Filter::contains("tags", "one"),
        Filter::contains_text("text", "one"),
        Filter::is_null("text"),
        Filter::exists("text"),
        Filter::ne("text", "one"),
        Filter::not_in("text", json!(["one"])),
        !Filter::eq("text", "one"),
        Filter::ne("integer", 1),
        !Filter::eq("integer", 1),
    ] {
        let error = searched(filter.clone()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported, "{filter:?}");
    }
}

#[tokio::test]
async fn test_vector_prefilter_requires_indexed_scalar_field() {
    let error = searched(Filter::eq("text", "hello")).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(error.to_string().contains("must be indexed"), "{error}");
    let between = searched(Filter::between("number", 1, 3)).await.unwrap();
    assert_eq!(between, doc! { "number": { "$gte": 1.0, "$lte": 3.0 } });
    let nothing: Vec<Bson> = Vec::new();
    let never = searched(Filter::eq("integer", true)).await.unwrap();
    assert_eq!(never, doc! { "_id": { "$in": nothing } });
}

#[tokio::test]
async fn test_object_id_filter_keeps_native_identity() {
    let fields = [Field::key("id", object_id()), Field::vector("vector", 2)];
    let (fake, table) = opened("objects", Definition::new(fields).unwrap()).await;
    let key = ObjectId::new();
    let filter = Filter::eq("id", key.to_hex());
    table.list(List::new().filter(filter)).await.unwrap();
    let expected = doc! {
        "$expr": {
            "$and": [
                { "$eq": [{ "$type": "$_id" }, "objectId"] },
                { "$eq": ["$_id", { "$literal": key }] },
            ]
        }
    };
    let command = last(&fake, "find");
    assert_eq!(*command.get_document("filter").unwrap(), expected);
    assert_eq!(*table.definition().key_type(), object_id());
    assert_ne!(object_id(), FieldType::Text);
}
