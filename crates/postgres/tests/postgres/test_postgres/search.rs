//! Searches.

use agent_framework_sql::testing::FakeDatabase;
use agent_framework_sql::{SqlValue, Statement};
use agent_framework_types::ErrorKind;
use agent_framework_vectors::tools::SearchTool;
use agent_framework_vectors::{Filter, IndexKind, Param, ParamType, Search, UpsertOptions, Vector};
use serde_json::{Value, json};

use crate::conftest::{Embedder, Shape, documents, object, record};

fn vector_options(name: &str, value: impl Into<Value>) -> Search {
    Search::vector(vec![1.0_f32, 0.0, 0.0]).provider_option(name, value)
}

#[tokio::test]
async fn test_search_threshold_before_paging_and_alias_collision() {
    for index in [IndexKind::Flat, IndexKind::Default] {
        for exact in [None, Some(true)] {
            let database = FakeDatabase::default();
            let documents = documents(
                &database,
                Shape {
                    index: index.clone(),
                    ..Shape::default()
                },
            );
            let mut search = Search::vector(vec![1.0_f32, 0.0, 0.0])
                .filter(Filter::gt("number", 3))
                .score_threshold(0.2)
                .top(2)
                .skip(1);
            if let Some(exact) = exact {
                search = search.provider_option("exact", exact);
            }
            let results = documents.search(search).await.unwrap();
            assert_eq!(results.metadata["approximate"], false);
            let Statement { text, values } = database.last();
            let place = |part: &str| text.find(part).unwrap_or_else(|| panic!("{part}: {text}"));
            assert!(place("<= $3::float8") < place("ORDER BY"));
            assert!(place("ORDER BY") < place("LIMIT $4::int8 OFFSET $5::int8"));
            assert!(
                text.contains(" + 0 ASC"),
                "an exact search leaves the index alone"
            );
            assert_eq!(values[1], SqlValue::Integer(3));
            assert_eq!(values[3..], [2, 1].map(SqlValue::Integer));
            let (columns, _) = text.split_once(" FROM ").unwrap();
            assert_eq!(
                columns.matches("\"dense vector\"").count(),
                1,
                "only for the distance"
            );
        }
    }
}

#[tokio::test]
async fn test_numeric_sequences_adapted_for_storage_and_search() {
    for (storage, place) in [("vector", "::vector"), ("halfvec", "::vector::halfvec")] {
        let database = FakeDatabase::with_rows(vec![vec!["one".into()]]);
        let options = vec![("postgres.vector_type", json!(storage))];
        let documents = documents(
            &database,
            Shape {
                options,
                ..Shape::default()
            },
        );
        let expected = SqlValue::Vector(Vector::F32(vec![0.0, 1.0, 2.0]));
        for vector in [
            Vector::I64(vec![0, 1, 2]),
            Vector::F64(vec![0.0, 1.0, 2.0]),
            Vector::U8(vec![0, 1, 2]),
        ] {
            let records = [record("one", json!({"embedding": vector.to_json()}))];
            let options = UpsertOptions::keep_vectors();
            documents.upsert_with(&records, &options).await.unwrap();
            assert_eq!(database.last().values.last(), Some(&expected));
            assert!(database.last().text.contains(&format!("$6{place})")));
            // The fake database gives a row that is no result, so only the statement counts.
            let _ = documents.search(Search::vector(vector)).await;
            assert_eq!(database.last().values[0], expected);
            assert!(database.last().text.contains(&format!("$1{place})")));
        }
    }
}

#[tokio::test]
async fn test_search_tool_param_without_default() {
    for required in [false, true] {
        let database = FakeDatabase::default();
        let documents = documents(&database, Shape::default()).with_embedder(Embedder::default());
        let mut parameter = Param::new("text", ParamType::Text);
        if required {
            parameter = parameter.required();
        }
        let filter = Filter::eq("id", "one").and(Filter::eq("text", parameter));
        let tool = SearchTool::new(documents).filter(filter).build().unwrap();
        let ask = |arguments: Value| tool.invoke(object(arguments), <_>::default());
        ask(json!({"query": "find", "text": "provided"}))
            .await
            .unwrap();
        let Statement { text, values } = database.last();
        assert!(
            text.contains("\"body \"\"text\"\"\" COLLATE \"C\" = $3::text"),
            "{text}"
        );
        assert_eq!(values[1..3], ["one", "provided"]);
        let without = ask(json!({"query": "find"})).await;
        assert_eq!(without.is_err(), required);
        if !required {
            let Statement { text, values } = database.last();
            assert!(!text.contains("\"body \"\"text\"\"\" COLLATE"), "{text}");
            assert_eq!(values[1], "one");
        }
    }
}

#[tokio::test]
async fn test_unknown_or_inapplicable_search_options() {
    for index in [IndexKind::Flat, IndexKind::Default] {
        let database = FakeDatabase::default();
        let documents = documents(
            &database,
            Shape {
                index,
                ..Shape::default()
            },
        );
        for search in [
            vector_options("typo", 1),
            vector_options("exact", "yes"),
            vector_options("exact", false),
            vector_options("hnsw_ef_search", 10),
            vector_options("ivfflat_probes", 2),
        ] {
            assert!(documents.search(search).await.is_err());
        }
        assert_eq!(database.events(), Vec::new());
    }
}

#[tokio::test]
async fn test_unsupported_query_modes() {
    let database = FakeDatabase::default();
    let documents = documents(&database, Shape::default());
    let vector = || vec![1.0_f32, 0.0, 0.0];
    for search in [
        Search::text("text").with_vector(vector()).hybrid(),
        Search::text("text"),
        Search::vector(vector()).keyword_field("text"),
    ] {
        let error = documents.search(search).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported, "{error}");
    }
    assert_eq!(database.events(), Vec::new());
}
