//! Values of other people in a filter, and the order of a list.

use agent_framework_redis::Storage;
use agent_framework_types::ErrorKind;
use agent_framework_vectors::conformance::{HOSTILE_TEXTS, MARKER};
use agent_framework_vectors::store::Order;
use agent_framework_vectors::{Filter, List};
use serde_json::{Value, json};

use crate::records::{STORAGES, Table, ids, keep, last, params, query, ready, record};

/// All operators that take a text, for a text and for a list.
fn filters(text: &str) -> Vec<Filter> {
    let both = || [text, "other"];
    vec![
        Filter::eq("text", text),
        Filter::ne("text", text),
        Filter::gt("text", text),
        Filter::gte("text", text),
        Filter::lt("text", text),
        Filter::lte("text", text),
        Filter::between("text", text, text),
        Filter::is_in("text", both()),
        Filter::not_in("text", both()),
        Filter::starts_with("text", text),
        Filter::ends_with("text", text),
        Filter::contains_text("text", text),
        Filter::contains("tags", text),
        Filter::contains_any("tags", both()),
        Filter::contains_all("tags", both()),
        Filter::eq("id", text),
        !Filter::eq("text", text).or(Filter::contains("tags", text)),
    ]
}

#[tokio::test]
async fn no_value_gets_into_the_text_of_a_query() {
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        let mut sent = 0;
        for filter in filters(&format!("x}}) | @content:{{{MARKER}*\"'\\")) {
            fake.forget_commands();
            match table.list(List::new().filter(filter.clone())).await {
                Ok(_) => {
                    sent += 1;
                    assert!(!query(&fake).contains(MARKER), "{filter:?}");
                    let values = params(&last(&fake, "FT.SEARCH"));
                    assert!(!values.is_empty(), "{filter:?}");
                }
                Err(error) => assert_eq!(error.kind(), ErrorKind::Unsupported, "{filter:?}"),
            }
        }
        // JSON cannot say which texts are null, so it refuses `not_in`.
        let expected = match storage {
            Storage::Hash => 9,
            Storage::Json => 8,
        };
        assert_eq!(sent, expected);
    }
}

async fn found(table: &Table, filter: Filter) -> Vec<String> {
    let found = table.list(List::new().top(100).filter(filter)).await;
    ids(&found.unwrap())
        .into_iter()
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn a_hostile_text_finds_only_itself() {
    for storage in STORAGES {
        let (_fake, table) = ready(storage).await;
        let texts: Vec<_> = HOSTILE_TEXTS
            .iter()
            .filter(|text| text.trim() == **text)
            .collect();
        let records = texts.iter().map(|text| {
            let changes = json!({ "text": text, "tags": [text, "other"] });
            record(&format!("key {text}"), changes)
        });
        let records: Vec<_> = records.collect();
        table.upsert_with(&records, &keep()).await.unwrap();
        for text in &texts {
            let key = format!("key {text}");
            for filter in [
                Filter::eq("text", **text),
                Filter::is_in("text", [**text, "no such text"]),
                Filter::contains("tags", **text),
                Filter::contains_all("tags", [**text, "other"]),
                Filter::eq("id", key.as_str()),
            ] {
                assert_eq!(
                    found(&table, filter.clone()).await,
                    [key.as_str()],
                    "{filter:?}"
                );
            }
            let others = found(&table, Filter::ne("text", **text)).await;
            assert_eq!(others.len(), texts.len() - 1, "{text}");
        }
    }
}

/// The index cuts white space at the ends. So such a text is refused, and a filter with it finds nothing.
#[tokio::test]
async fn a_text_that_the_index_would_change_is_refused() {
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        let long = "a".repeat(4097);
        for text in [" ", "a ", "\ta", "a\0b", "a\u{1f}b", &long] {
            for changes in [json!({ "text": text }), json!({ "tags": [text] })] {
                let bad = record("bad", changes);
                let error = table.upsert_with(&[bad], &keep()).await.unwrap_err();
                assert_eq!(error.kind(), ErrorKind::InvalidValue);
                assert!(!error.message().contains(&long));
            }
            assert_eq!(found(&table, Filter::eq("text", text)).await, [""; 0]);
        }
        assert_eq!(fake.keys(), Vec::<String>::new());
    }
}

/// Redis puts the records without a value at the end, in both directions.
#[tokio::test]
async fn a_list_has_null_at_the_end() {
    let (_fake, table) = ready(Storage::Json).await;
    let one = |(key, number): (&str, Value)| record(key, json!({ "number": number }));
    let records = [("a", json!(2)), ("b", Value::Null), ("c", json!(1))].map(one);
    table.upsert_with(&records, &keep()).await.unwrap();
    for (list, expected) in [
        (
            List::new().order_by("number", Order::Ascending),
            ["c", "a", "b"],
        ),
        (
            List::new().order_by("number", Order::Descending),
            ["a", "c", "b"],
        ),
    ] {
        assert_eq!(ids(&table.list(list).await.unwrap()), expected);
    }
}

/// A caller such as the history of the framework reads another way then. A wrong order would be worse than an error.
#[tokio::test]
async fn an_impossible_order_is_refused() {
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        for list in [
            List::new().order_by("payload", Order::Ascending),
            List::new().order_by("tags", Order::Descending),
            List::new()
                .order_by("text", Order::Ascending)
                .order_by("number", Order::Ascending),
        ] {
            let error = table.list(list).await.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Unsupported);
        }
        assert_eq!(fake.texts(""), Vec::<String>::new());
    }
}
