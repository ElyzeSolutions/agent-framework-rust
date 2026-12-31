//! Searches.

use agent_framework_core::BoxFuture;
use agent_framework_core::embedding::{Embedding, EmbeddingClient, EmbeddingOptions, Embeddings};
use agent_framework_sql::testing::FakeDatabase;
use agent_framework_sql::{SqlValue, Statement};
use agent_framework_types::{Content, Result};
use agent_framework_vectors::tools::SearchTool;
use agent_framework_vectors::{Field, Filter, GetOptions, Metric, Param, ParamType, Search};
use serde_json::{Value, json};

use crate::conftest::{documents, object, record, row, small, write};

fn near(vector: &[f32]) -> Search {
    Search::vector(vector.to_vec())
}

#[tokio::test]
async fn test_exact_search_filters_and_threshold_before_paging() {
    let mut found = row("one", "first", 1, "[]");
    found.push(SqlValue::Float(0.2));
    let database = FakeDatabase::with_rows(vec![found]);
    let search = near(&[1.0, 0.0, 0.0])
        .filter(Filter::gte("count", 1))
        .score_threshold(0.25)
        .skip(1)
        .top(2);
    let results = documents(&database).search(search).await.unwrap();
    let metadata = json!({"distance_function": "DEFAULT", "approximate": false});
    assert_eq!(results.metadata, object(metadata));
    let results = results.collect().await.unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].record["id"], "one");
    assert!(results[0].record.get("embedding").is_none());
    assert_eq!(results[0].score, Some(0.2));
    let Statement { text, values } = database.last();
    let distance = "VECTOR_DISTANCE('cosine', CAST(@P1 AS VECTOR(3)), t.[vector [one]]])";
    assert!(text.contains(distance), "{text}");
    let place = |part: &str| text.find(part).unwrap_or_else(|| panic!("{part}: {text}"));
    assert!(place("d.[distance] <= @P3") < place("ORDER BY"));
    assert!(place("ORDER BY") < place("OFFSET @P5"));
    assert!(text.contains("t.[count] >= @P2"));
    assert_eq!(values[0], "[1.0,0.0,0.0]");
    let rest = [1.into(), SqlValue::Float(0.25), 2.into(), 1.into()];
    assert_eq!(values[1..], rest);
    let (columns, _) = text.split_once(" FROM ").unwrap();
    assert!(!columns.contains("[vector [one]]]"));
}

#[tokio::test]
async fn test_multiple_vector_columns_select_requested_dimensions_and_decode_values() {
    let database = FakeDatabase::new(|statement| {
        let vectors: [SqlValue; 2] = ["[1,0,0]".into(), "[0,1]".into()];
        let is_search = statement.text.contains("VECTOR_DISTANCE");
        let rest = if is_search {
            vec![0.0.into()]
        } else {
            vectors.to_vec()
        };
        Ok(vec![std::iter::once("first".into()).chain(rest).collect()])
    });
    let fields = vec![
        Field::vector("primary", 3),
        Field::vector("secondary", 2).stored_as("other]vector"),
    ];
    let items = small(&database, fields);
    let search = near(&[0.0, 1.0]).vector_field("secondary");
    let results = items.search(search).await.unwrap();
    let results = results.collect().await.unwrap();
    assert_eq!(results[0].record, json!({"id": "first"}));
    let distance = "CAST(@P1 AS VECTOR(2)), t.[other]]vector]";
    assert!(database.last().text.contains(distance));
    let options = GetOptions::new().include_vectors();
    let read = items.get_with(["first"], &options).await.unwrap();
    assert_eq!(read[0]["primary"], json!([1.0, 0.0, 0.0]));
    assert_eq!(read[0]["secondary"], json!([0.0, 1.0]));
}

#[tokio::test]
async fn test_metric_score_direction_and_threshold() {
    for (metric, name, distance, cutoff, expected) in [
        (Metric::CosineSimilarity, "cosine", 0.2, 0.2, 0.8),
        (Metric::DotProduct, "dot", -0.8, -0.8, 0.8),
        (Metric::NegativeDotProduct, "dot", -0.8, -0.8, -0.8),
        (Metric::EuclideanDistance, "euclidean", 0.2, 0.2, 0.2),
    ] {
        let database = FakeDatabase::with_rows(vec![vec!["first".into(), distance.into()]]);
        let items = small(&database, vec![Field::vector("v", 3).metric(metric)]);
        let search = near(&[1.0, 0.0, 0.0]).score_threshold(expected);
        let results = items.search(search).await.unwrap();
        let results = results.collect().await.unwrap();
        assert!((results[0].score.unwrap() - expected).abs() < 1e-9);
        let Statement { text, values } = database.last();
        assert!(text.contains(&format!("VECTOR_DISTANCE('{name}',")));
        assert!(text.contains("d.[distance] <= @P2"));
        assert!(matches!(values[1], SqlValue::Float(limit) if (limit - cutoff).abs() < 1e-9));
    }
}

struct Embedder;

impl EmbeddingClient for Embedder {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        _: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        let answers = inputs.iter().map(|_| Embedding::new([1.0_f32, 0.0, 0.0]));
        Box::pin(std::future::ready(Ok(answers.collect())))
    }
}

#[tokio::test]
async fn test_search_tool_resolves_filter_parameters_on_backend() {
    let database = FakeDatabase::default();
    let documents = documents(&database).with_embedder(Embedder);
    let needle = Param::new("needle", ParamType::Text);
    let filter = Filter::eq("id", "one").and(Filter::contains_text("text", needle));
    let tool = SearchTool::new(documents).filter(filter).build().unwrap();
    let ask = |arguments: Value| tool.invoke(object(arguments), <_>::default());
    ask(json!({"query": "sample", "needle": "[%_]"}))
        .await
        .unwrap();
    let Statement { text, values } = database.last();
    assert!(text.contains("CONVERT(VARBINARY(MAX)"));
    assert_eq!(values[1..3], ["one", "%[[]!%!_]%"]);
    ask(json!({"query": "sample"})).await.unwrap();
    let Statement { text, values } = database.last();
    assert!(!text.contains("LIKE"));
    assert_eq!(values[1], "one");
}

#[tokio::test]
async fn test_invalid_options_and_dimension_fail_before_io() {
    let database = FakeDatabase::default();
    let documents = documents(&database);
    let vector = || near(&[1.0, 0.0, 0.0]);
    for (search, text) in [
        (vector().provider_option("approximate", true), "approximate"),
        (
            Search::text("query")
                .with_vector(vec![1.0_f32, 0.0, 0.0])
                .hybrid(),
            "hybrid",
        ),
        (near(&[1.0, 0.0]), "dimensions"),
        (vector().score_threshold(f64::INFINITY), "finite"),
    ] {
        let error = documents.search(search).await.err().unwrap();
        assert!(error.to_string().contains(text), "{error}");
    }
    let records = [
        record("one", json!({})),
        record("two", json!({"embedding": [1]})),
    ];
    let error = write(&documents, &records).await.unwrap_err();
    assert!(error.to_string().contains("index 1"), "{error}");
    assert_eq!(database.events(), Vec::new());
}
