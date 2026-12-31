//! Filters in the language of Redis Search.

use agent_framework_redis::Storage;
use agent_framework_types::{Error, ErrorKind};
use agent_framework_vectors::{Filter, List, Operator, Search};

use crate::records::{STORAGES, Table, last, params, query, ready};

async fn refused(table: &Table, filter: Filter) -> Error {
    let error = table.list(List::new().filter(filter)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    error
}

/// A value is next to the query and not in its text. So nothing in it needs an escape, only the backslash has its own rule.
#[tokio::test]
async fn test_prepare_filter() {
    let is_never = |name: &str| format!("ismissing(@{name}) -ismissing(@{name})");
    let cases: [(Filter, String, &[&str]); 10] = [
        (
            Filter::eq("text", "Hello,*|{a}\\$"),
            "@content:{$p0}".to_owned(),
            &["Hello,*|{a}\\\\$"],
        ),
        (Filter::eq("text", ""), "@content:{\"\"}".to_owned(), &[]),
        (Filter::eq("number", true), is_never("number"), &[]),
        (Filter::eq("enabled", 1), is_never("enabled"), &[]),
        (
            Filter::eq("enabled", true),
            "@enabled:{true}".to_owned(),
            &[],
        ),
        (
            Filter::gt("number", 1),
            "@number:[($p0 +inf]".to_owned(),
            &["1.0"],
        ),
        (
            Filter::between("number", 1, 2),
            "@number:[$p0 $p1]".to_owned(),
            &["1.0", "2.0"],
        ),
        (
            Filter::exists("text"),
            "(-(ismissing(@content)))".to_owned(),
            &[],
        ),
        (
            Filter::ne("text", "red"),
            "((-(ismissing(@content))) (-(@content:{$p0})))".to_owned(),
            &["red"],
        ),
        (
            Filter::contains("tags", "red"),
            "@tags:{$p0}".to_owned(),
            &["red"],
        ),
    ];
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        for (filter, fragment, values) in &cases {
            let list = List::new().filter(filter.clone());
            assert_eq!(table.list(list).await.unwrap().len(), 0);
            let query = query(&fake);
            assert!(query.contains(fragment), "{query}\n{fragment}");
            let params = params(&last(&fake, "FT.SEARCH"));
            let params = params.iter().map(|(_, value)| value.as_slice());
            let values = values.iter().map(|value| value.as_bytes());
            assert!(params.eq(values), "{filter:?}");
        }
    }
}

#[tokio::test]
async fn test_unsupported_text_and_native_filters() {
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        for operator in [
            Operator::StartsWith,
            Operator::EndsWith,
            Operator::ContainsText,
            Operator::Provider("redis.raw".to_owned()),
        ] {
            refused(&table, Filter::new("text", operator, "*")).await;
        }
        assert_eq!(fake.texts(""), Vec::<String>::new());
    }
}

#[tokio::test]
async fn test_json_string_null_dependent_filters_rejected() {
    let (_fake, table) = ready(Storage::Json).await;
    for filter in [
        Filter::is_null("text"),
        Filter::is_not_null("text"),
        Filter::not_in("text", ["red"]),
    ] {
        let error = refused(&table, filter).await;
        let text = error.message();
        assert!(text.contains("cannot distinguish null"), "{error}");
    }
}

#[tokio::test]
async fn test_unsupported_filters_fail_before_redis_io() {
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        let filter = Filter::contains_text("text", "word");
        let error = refused(&table, filter.clone()).await;
        assert!(error.message().contains("contains_text"), "{error}");
        let search = Search::vector([1.0, 0.0]).filter(filter);
        let error = table.search(search).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported);
        assert!(error.message().contains("contains_text"), "{error}");
        assert_eq!(fake.texts(""), Vec::<String>::new());
    }
}
