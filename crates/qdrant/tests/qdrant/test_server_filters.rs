//! `test_server_filters.py`: what the filters find on a server. Here the server of the tests reads them.

use agent_framework_core::{BoxFuture, ToolContext};
use agent_framework_types::{Content, ErrorKind, JsonMap, Result};
use agent_framework_vectors::embedding::{EmbeddingClient, EmbeddingOptions, Embeddings};
use agent_framework_vectors::tools::SearchTool;
use agent_framework_vectors::{
    Definition, Field, FieldType, Filter, List, Order, Param, ParamType, Search,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::support::server::Server;
use crate::support::{Table, definition, find, found_ids, ids, map, open, record, write};

async fn server_with(records: &[JsonMap]) -> (Server, Table) {
    let server = Server::new();
    let table = open(&server.service, "test", definition()).unwrap();
    table.ensure_exists().await.unwrap();
    write(&table, records).await.unwrap();
    server.service.forget();
    (server, table)
}

async fn payloads() -> (Server, Table) {
    let (server, table) = server_with(&[]).await;
    let payloads = [
        json!({}),
        json!({"body": null, "tags": null}),
        json!({"body": "", "tags": []}),
        json!({"body": "x' OR true %_*", "tags": ["one", "two"], "integer": 1, "price": 1.0, "flag": true}),
        json!({"body": "other", "tags": ["two", true, 1.0], "integer": 2, "price": 2.0, "flag": false}),
        json!({"body": "one", "tags": [null], "integer": i64::MAX}),
        json!({"body": "two", "integer": i64::MIN}),
    ];
    for (id, payload) in (0..).zip(payloads) {
        server.put("test", id, payload);
    }
    (server, table)
}

/// The ids that a filter finds, after the way through the store.
async fn matches(server: &Server, table: &Table, filter: Filter) -> Value {
    server.service.forget();
    // Some of the records have no payload, so the answer is an error. The request counts here.
    drop(table.list(List::new().filter(filter)).await);
    let seen = server.service.seen();
    server.matches("test", &seen[0].body["filter"]).into()
}

#[tokio::test]
async fn test_server_native_portable_semantics() {
    let (server, table) = payloads().await;
    let none: [&str; 0] = [];
    let max = i64::MAX;
    let is = Filter::eq;
    for (filter, expected) in [
        (Filter::exists("text"), json!([1, 2, 3, 4, 5, 6])),
        (Filter::is_null("text"), json!([1])),
        (Filter::is_not_null("text"), json!([2, 3, 4, 5, 6])),
        (Filter::ne("text", "other"), json!([1, 2, 3, 5, 6])),
        (Filter::eq("text", "x' OR true %_*"), json!([3])),
        (Filter::is_in("text", json!(["other", null])), json!([4])),
        (
            Filter::not_in("text", ["other"].to_vec()),
            json!([2, 3, 5, 6]),
        ),
        (
            Filter::not_in("text", none.to_vec()),
            json!([2, 3, 4, 5, 6]),
        ),
        (Filter::is_in("text", none.to_vec()), json!([])),
        (Filter::exists("tags"), json!([1, 2, 3, 4, 5])),
        (Filter::is_null("tags"), json!([1])),
        (Filter::is_not_null("tags"), json!([2, 3, 4, 5])),
        (Filter::contains("tags", "two"), json!([3, 4])),
        (Filter::contains("tags", true), json!([4])),
        (Filter::contains("tags", 1), json!([4])),
        (
            Filter::contains_any("tags", ["one", "two"].to_vec()),
            json!([3, 4]),
        ),
        (Filter::contains_any("tags", none.to_vec()), json!([])),
        (
            Filter::contains_all("tags", ["one", "two"].to_vec()),
            json!([3]),
        ),
        (
            Filter::contains_all("tags", none.to_vec()),
            json!([2, 3, 4, 5]),
        ),
        (Filter::eq("integer", max), json!([5])),
        (Filter::ne("integer", max), json!([3, 4, 6])),
        (Filter::eq("integer", i64::MIN), json!([6])),
        (Filter::eq("integer", 1.0), json!([3])),
        (Filter::eq("integer", true), json!([])),
        (Filter::eq("flag", 1), json!([])),
        (Filter::eq("flag", true), json!([3])),
        (Filter::eq("number", 1), json!([3])),
        (Filter::gt("number", 1), json!([4])),
        (Filter::gte("number", 1), json!([3, 4])),
        (Filter::lt("number", 2), json!([3])),
        (Filter::lte("number", 2), json!([3, 4])),
        (Filter::between("number", 1, 2), json!([3, 4])),
        (Filter::gt("integer", (1_i64 << 53) - 1), json!([5])),
        (Filter::is_in("id", [0, 3].to_vec()), json!([0, 3])),
        (
            Filter::not_in("id", [0, 3].to_vec()),
            json!([1, 2, 4, 5, 6]),
        ),
        (Filter::is_null("id"), json!([])),
        (!is("text", "other"), json!([0, 1, 2, 3, 5, 6])),
        (
            Filter::exists("text").and(Filter::is_null("text").or(is("text", "other"))),
            json!([1, 4]),
        ),
        (
            !Filter::gte("integer", 1).and(Filter::eq("flag", true)),
            json!([0, 1, 2, 4, 5, 6]),
        ),
    ] {
        let found = matches(&server, &table, filter.clone()).await;
        assert_eq!(found, expected, "{filter:?}");
    }
}

/// Every text has this vector.
struct OneVector;

impl EmbeddingClient for OneVector {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        _: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        let vectors = inputs.iter().map(|_| [1.0_f32, 0.0, 0.0]).collect();
        Box::pin(std::future::ready(Ok(vectors)))
    }
}

#[tokio::test]
async fn test_filtered_get_search_and_tool_params() {
    let (_server, table) = server_with(&[
        record(1, json!({"text": "tenant-a", "embedding": [3, 0, 0]})),
        record(2, json!({"text": "tenant-b", "embedding": [2, 0, 0]})),
        record(3, json!({"text": "tenant-a", "embedding": [1, 0, 0]})),
    ])
    .await;
    let filter = Filter::eq("text", "tenant-a");
    let page = List::new().filter(filter.clone()).top(1).skip(1);
    assert_eq!(ids(&table.list(page.clone()).await.unwrap()), [3]);
    let error = table.list(page.order_by("number", Order::Ascending)).await;
    assert_eq!(error.unwrap_err().kind(), ErrorKind::Unsupported);
    let search = Search::vector([1.0, 0.0, 0.0]).filter(filter);
    let found = find(&table, search.clone().top(1).skip(1)).await.unwrap();
    assert_eq!(found_ids(&found), [3]);
    let found = find(&table, search.score_threshold(4.0)).await.unwrap();
    assert_eq!(found, []);

    let table = table.with_embedder(OneVector);
    let tenant = |ty| Param::new("tenant", ty);
    let run = |tool: agent_framework_core::Tool, arguments: Value| async move {
        let output = tool.invoke(map(arguments), ToolContext::default()).await;
        let output = output.unwrap();
        let texts = output
            .iter()
            .map(|content| content.as_text().unwrap().to_owned());
        texts.collect::<Vec<_>>()
    };
    let tool = SearchTool::new(table.clone())
        .filter(Filter::eq("text", tenant(ParamType::Text).required()))
        .map(|found| found.record["text"].as_str().unwrap().to_owned())
        .build()
        .unwrap();
    let texts = run(tool, json!({"query": "test", "tenant": "tenant-a"})).await;
    assert_eq!(texts, ["tenant-a", "tenant-a"]);

    let optional = tenant(ParamType::Text.or_null())
        .default_value(Value::Null)
        .omit_if_null();
    let tool = SearchTool::new(table)
        .filter(Filter::gte("integer", 2).and(Filter::eq("text", optional)))
        .map(|found| found.record["id"].to_string())
        .build()
        .unwrap();
    assert_eq!(
        run(tool.clone(), json!({"query": "test"})).await,
        ["2", "3"]
    );
    let texts = run(tool, json!({"query": "test", "tenant": "tenant-a"})).await;
    assert_eq!(texts, ["3"]);
}

#[tokio::test]
async fn test_missing_payload_is_not_fabricated() {
    let (_server, table) = payloads().await;
    let error = table.get([0]).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert!(error.to_string().contains("missing"), "{error}");
}

#[tokio::test]
async fn test_ordering_rejected_with_nulls_and_offsets() {
    let (server, table) = server_with(&[
        record(1, json!({"number": null})),
        record(2, json!({"number": 2.0})),
        record(3, json!({"number": 1.0})),
    ])
    .await;
    for skip in [0, 2] {
        let list = List::new().order_by("number", Order::Ascending);
        let error = table.list(list.skip(skip).top(1)).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported);
    }
    assert!(server.service.seen().is_empty());
}

#[tokio::test]
async fn test_ordered_reads_rejected_with_large_ties() {
    let make = |id: u32| {
        let number = f64::from(id / 700);
        record(id, json!({"number": number, "flag": id.is_multiple_of(2)}))
    };
    let records: Vec<_> = (0..1000).rev().map(make).collect();
    let (server, table) = server_with(&records).await;
    for order in [Order::Ascending, Order::Descending] {
        for filter in [None, Some(Filter::eq("flag", true))] {
            for skip in [0, 253, 1000] {
                let list = List::new().order_by("number", order).filter(filter.clone());
                let error = table.list(list.top(300).skip(skip)).await.unwrap_err();
                assert_eq!(error.kind(), ErrorKind::Unsupported);
            }
        }
    }
    assert!(server.service.seen().is_empty());
    let all = table.list(List::new().top(1005)).await.unwrap();
    assert_eq!(ids(&all), (0..1000).collect::<Vec<_>>());
}

/// A key of this framework has a sign, so the biggest one is smaller than in Python.
#[tokio::test]
async fn test_portable_integer_key_filters() {
    let keys = [0, 1, 2, (1_i64 << 53) + 1, i64::MAX];
    let records = keys.map(|key| record(key, json!({"integer": 0, "number": 0.0})));
    let (_server, table) = server_with(&records).await;
    for (value, same) in [
        (json!(1.0), Some(1)),
        (json!(true), None),
        (json!(false), None),
        (json!(1.5), None),
        (json!(-1), None),
        (json!("1"), None),
        (json!((1_i64 << 53) + 1), Some((1_i64 << 53) + 1)),
        (json!(i64::MAX), Some(i64::MAX)),
        (json!(2.0_f64.powi(63)), None),
        (json!(u64::MAX), None),
        (json!(f64::MAX), None),
    ] {
        let list = json!([value, true, null, "invalid"]);
        for (filter, is_not) in [
            (Filter::eq("id", value.clone()), false),
            (Filter::ne("id", value.clone()), true),
            (Filter::is_in("id", list.clone()), false),
            (Filter::not_in("id", list), true),
        ] {
            let expected = keys.iter().filter(|key| (Some(**key) == same) != is_not);
            let expected: Vec<_> = expected.collect();
            let found = table.list(List::new().filter(filter.clone())).await;
            assert_eq!(json!(ids(&found.unwrap())), json!(expected), "{filter:?}");
        }
    }
}

#[tokio::test]
async fn test_uuid_key_filters_preserve_identity() {
    for ty in [FieldType::Text, FieldType::Uuid] {
        let server = Server::new();
        let definition = Definition::new([Field::key("id", ty)]).unwrap();
        let table = open(&server.service, "test", definition).unwrap();
        table.ensure_exists().await.unwrap();
        let (one, two) = (
            Uuid::from_u128(1).to_string(),
            Uuid::from_u128(2).to_string(),
        );
        let records = [&one, &two].map(|id| map(json!({ "id": id })));
        write(&table, &records).await.unwrap();
        let of_other_type = [Filter::eq("id", 1.0), Filter::eq("id", true)];
        if table.definition().key_type() == &FieldType::Uuid {
            // The framework says already that this is a mistake.
            for filter in of_other_type {
                let error = table.list(List::new().filter(filter)).await.unwrap_err();
                assert_eq!(error.kind(), ErrorKind::InvalidType);
            }
            let list = List::new().filter(Filter::is_in("id", [one.as_str()]));
            assert_eq!(ids(&table.list(list).await.unwrap()), [one.as_str()]);
            let list = List::new().filter(Filter::not_in("id", [one.as_str()]));
            assert_eq!(ids(&table.list(list).await.unwrap()), [two.as_str()]);
            continue;
        }
        let [number, flag] = of_other_type;
        for (filter, expected) in [
            (Filter::eq("id", one.as_str()), vec![&one]),
            (Filter::ne("id", one.as_str()), vec![&two]),
            (number, vec![]),
            (flag, vec![]),
            (Filter::is_in("id", json!([one, 1, true])), vec![&one]),
            (Filter::not_in("id", json!([one, 1, true])), vec![&two]),
        ] {
            let found = table
                .list(List::new().filter(filter.clone()))
                .await
                .unwrap();
            assert_eq!(json!(ids(&found)), json!(expected), "{filter:?}");
        }
    }
}
