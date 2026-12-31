//! Filters.

use agent_framework_core::{ToolContext, ToolError};
use agent_framework_types::{ErrorKind, JsonMap, Result};
use agent_framework_vectors::testing::FakeService;
use agent_framework_vectors::tools::SearchTool;
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, Filter, InMemoryStore, List, Param, ParamType,
};
use serde_json::{Value, json};

use crate::support::odata::parse;
use crate::support::{
    Person, collection, definition, find, keep, last, open, preview, record, rows, service, store,
    vector,
};
use agent_framework_azure_ai_search::AzureSearchStore;

async fn sent(filter: Filter) -> Result<Value> {
    let (service, table) = collection();
    let found = table.list(List::new().filter(filter)).await;
    if found.is_err() {
        assert!(service.seen().is_empty());
    }
    found?;
    Ok(last(&service)["filter"].clone())
}

#[tokio::test]
async fn test_search_tool_param_without_default_preserves_unset() {
    for is_required in [false, true] {
        let (service, table) = collection();
        let mut param = Param::new("body", ParamType::Text);
        if is_required {
            param = param.required();
        }
        assert_eq!(param.is_required(), is_required);
        let page = |name: &str, default: i64, minimum: i64| {
            let param = Param::new(name, ParamType::Integer);
            param.default_value(default).minimum(minimum).maximum(10)
        };
        let tool = SearchTool::new(table)
            .filter(Filter::eq("active", true).and(Filter::eq("body", param)))
            .top(page("limit", 2, 1))
            .skip(page("offset", 0, 0))
            .map(|found| found.record["body"].as_str().unwrap().to_owned())
            .build()
            .unwrap();
        let required = if is_required {
            json!(["query", "body"])
        } else {
            json!(["query"])
        };
        assert_eq!(tool.spec().parameters["required"], required);
        let ask = |arguments: Value| {
            let arguments = serde_json::from_value(arguments).unwrap();
            tool.invoke(arguments, ToolContext::default())
        };
        let answer =
            ask(json!({ "query": "hotel", "body": "O'Brien", "limit": 3, "offset": 1 })).await;
        assert_eq!(answer.unwrap()[0].as_text(), Some("quoted 'text'"));
        let request = last(&service);
        assert_eq!(
            request["filter"],
            "(active eq true and content eq 'O''Brien')"
        );
        assert_eq!((&request["top"], &request["skip"]), (&json!(3), &json!(1)));
        assert_eq!(request["vectorQueries"][0]["text"], "hotel");
        assert_eq!(request["vectorQueries"][0]["k"], 4);
        let answer = ask(json!({ "query": "hotel" })).await;
        if is_required {
            let error = answer.unwrap_err();
            assert!(matches!(error, ToolError::InvalidArguments(_)), "{error:?}");
            assert!(format!("{error:?}").contains("body"), "{error:?}");
            assert_eq!(service.seen().len(), 1);
        } else {
            answer.unwrap();
            let request = last(&service);
            assert_eq!(request["filter"], "(active eq true)");
            assert_eq!((&request["top"], &request["skip"]), (&json!(2), &json!(0)));
        }
    }
}

#[tokio::test]
async fn test_search_tool_nullable_param_omits_only_optional_leaf() {
    for (arguments, expected) in [
        (json!({ "query": "hotel" }), "(active eq true)"),
        (
            json!({ "query": "hotel", "body": null }),
            "(active eq true)",
        ),
        (
            json!({ "query": "hotel", "body": "hotel" }),
            "(active eq true and content eq 'hotel')",
        ),
    ] {
        let (service, table) = collection();
        let param = Param::new("body", ParamType::Text.or_null())
            .default_value(Value::Null)
            .omit_if_null();
        let tool = SearchTool::new(table)
            .filter(Filter::eq("active", true).and(Filter::eq("body", param)))
            .build()
            .unwrap();
        let arguments = serde_json::from_value(arguments).unwrap();
        tool.invoke(arguments, ToolContext::default())
            .await
            .unwrap();
        assert_eq!(last(&service)["filter"], expected);
    }
}

#[tokio::test]
async fn test_prepare_filter() {
    for (filter, expected) in [
        (Filter::eq("body", "O'Brien"), "content eq 'O''Brien'"),
        (Filter::gte("price", 3), "price ge 3"),
        (Filter::eq("active", true), "active eq true"),
        (Filter::eq("price", true), "false"),
        (Filter::eq("active", 1), "false"),
        (
            Filter::between("price", 2, 4),
            "(price ge 2 and price le 4)",
        ),
        (
            Filter::is_in("body", ["a", "b'b"]),
            "(content eq 'a' or content eq 'b''b')",
        ),
        (
            Filter::not_in("price", [1]),
            "(price ne null and not ((price eq 1)))",
        ),
        (Filter::is_in("price", json!([])), "false"),
        (
            Filter::contains("tags", "O'Brien"),
            "(tags/any(v: v eq 'O''Brien'))",
        ),
        (
            Filter::contains_all("tags", ["x", "y"]),
            "(tags/any(v: v eq 'x') and tags/any(v: v eq 'y'))",
        ),
        (Filter::contains_any("tags", json!([])), "false"),
        (Filter::contains("tags", 1), "(false)"),
        (
            Filter::new("body", "azure_ai_search.match", "cat' or dog"),
            "search.ismatch('cat'' or dog', 'content', 'simple', 'any')",
        ),
        (
            !Filter::any([Filter::lt("price", 1), Filter::gt("price", 4)]),
            "not ((price lt 1 or price gt 4))",
        ),
    ] {
        assert_eq!(sent(filter).await.unwrap(), expected);
        parse(expected).unwrap();
    }
}

/// The service and the store in memory give the same answer. A record in Rust always has its fields, so only the service sees a document
/// without the field.
#[tokio::test]
async fn test_not_in_null_and_missing_match_in_memory() {
    for (document, excluded, expected) in [
        (json!({}), json!([1]), false),
        (json!({ "price": null }), json!([1]), false),
        (json!({ "price": 1 }), json!([1]), false),
        (json!({ "price": 2 }), json!([1]), true),
        (json!({}), json!([]), false),
        (json!({ "price": null }), json!([]), false),
        (json!({ "price": 1 }), json!([]), true),
    ] {
        let text = if excluded == json!([]) {
            "(price ne null and not (false))"
        } else {
            "(price ne null and not ((price eq 1)))"
        };
        let filter = Filter::not_in("price", excluded);
        assert_eq!(sent(filter.clone()).await.unwrap(), text);
        assert_eq!(parse(text).unwrap().fits(&document), expected);
        if document.get("price").is_some() {
            let store = InMemoryStore::new();
            let table: Collection<JsonMap> =
                Collection::open(&store, "test-index", definition()).unwrap();
            table.ensure_exists().await.unwrap();
            let record = record("one", document);
            table.upsert_with(&[record], &keep()).await.unwrap();
            let found = table.list(List::new().filter(filter)).await.unwrap();
            assert_eq!(found.len(), usize::from(expected));
        }
    }
}

#[tokio::test]
async fn test_get_and_search_share_prepare_filter() {
    let (service, table) = collection();
    let filter = Filter::eq("body", "O'Brien");
    let list = List::new().filter(filter.clone());
    table.list(list).await.unwrap();
    find(&table, vector().filter(filter)).await.unwrap();
    let seen = service.seen();
    assert_eq!(seen.len(), 2);
    for request in seen {
        assert_eq!(request.body["filter"], "content eq 'O''Brien'");
    }
}

#[tokio::test]
async fn test_read_validation_precedes_query_identity() {
    let service = service();
    let person = Person::new("token");
    let store = AzureSearchStore::new(preview(&service).for_person(person.clone()));
    let table = open(&store, definition()).unwrap();
    let filter = Filter::contains_text("body", "hotel");
    let listed = table.list(List::new().filter(filter.clone())).await;
    let found = find(&table, vector().filter(filter)).await;
    for error in [listed.unwrap_err(), found.unwrap_err()] {
        assert_eq!(error.kind(), ErrorKind::Unsupported);
        let expected = "literal 'contains_text'";
        assert!(error.message().contains(expected), "{error}");
    }
    assert_eq!(person.asked(), 0);
    assert!(service.seen().is_empty());
}

#[tokio::test]
async fn test_unsupported_filters_fail_before_io() {
    for filter in [
        Filter::ne("body", "x"),
        Filter::exists("body"),
        Filter::is_null("body"),
        Filter::is_not_null("body"),
        Filter::contains_text("body", "cat"),
        Filter::starts_with("body", "cat"),
        Filter::ends_with("body", "cat"),
        Filter::is_in("body", json!([null])),
        Filter::contains_all("tags", json!([])),
        Filter::eq("tags", json!(["a"])),
        Filter::new("body", "azure_ai_search.unsupported", "x"),
    ] {
        let error = sent(filter.clone()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported, "{filter:?}");
    }
}

#[tokio::test]
async fn test_filters_validate_even_with_no_documents() {
    let service = FakeService::new(|_| rows(&[]));
    let table = open(&store(&service), definition()).unwrap();
    let error = find(&table, vector().filter(Filter::is_null("body"))).await;
    assert_eq!(error.unwrap_err().kind(), ErrorKind::Unsupported);
    assert!(service.seen().is_empty());
    let found = find(&table, vector().filter(Filter::eq("body", "x"))).await;
    assert_eq!(found.unwrap().len(), 0);
}

#[tokio::test]
async fn test_date_filter_rejected_instead_of_constant_false() {
    let date = "2026-09-08T00:00:00Z";
    for filter in [
        Filter::eq("created", date),
        Filter::is_in("created", [date]),
        Filter::not_in("created", [date]),
    ] {
        let service = service();
        let definition = Definition::new([
            Field::key("key", FieldType::Text),
            Field::data("created", FieldType::DateTime).indexed(),
        ]);
        let table = open(&store(&service), definition.unwrap()).unwrap();
        let error = table.list(List::new().filter(filter)).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported);
        assert!(error.message().contains("date comparisons"), "{error}");
        assert!(service.seen().is_empty());
    }
}
