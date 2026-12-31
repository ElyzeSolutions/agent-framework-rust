use agent_framework_vectors::tools::SearchTool;
use agent_framework_vectors::{
    Collection, Definition, Element, Field, FieldType, Filter, Generate, GetOptions, List, Metric,
    Param, ParamType, Search, UpsertOptions,
};
use serde_json::{Value, json};

use super::{found, ids, with_database, write};
use crate::conftest::{Embedder, Shape, object, record};

fn near(actual: &Value, expected: &[f64], tolerance: f64) {
    let actual: Vec<f64> = serde_json::from_value(actual.clone()).unwrap();
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{actual} {expected}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in POSTGRES_TEST_CONNECTION_STRING"]
async fn test_metric_units_threshold_ranking_and_offset() {
    let two = &["same", "orthogonal"][..];
    let root = 2.0_f64.sqrt();
    for (metric, query, expected, threshold, accepted) in [
        (Metric::Default, 1.0_f32, [0.0, 1.0, 2.0], 1.0, two),
        (Metric::CosineDistance, 1.0, [0.0, 1.0, 2.0], 1.0, two),
        (Metric::CosineSimilarity, 1.0, [1.0, 0.0, -1.0], 0.0, two),
        (Metric::DotProduct, 2.0, [2.0, 0.0, -2.0], 0.0, two),
        (Metric::NegativeDotProduct, 2.0, [-2.0, 0.0, 2.0], 0.0, two),
        (Metric::EuclideanDistance, 1.0, [0.0, root, 2.0], 1.5, two),
        (Metric::Manhattan, 2.0, [1.0, 3.0, 3.0], 1.0, &["same"]),
    ] {
        with_database(|database| async move {
            let shape = Shape {
                metric,
                ..Shape::default()
            };
            let documents = database.create(shape.definition()).await;
            write(
                &documents,
                &[
                    record("opposite", json!({"embedding": [-1.0, 0.0, 0.0]})),
                    record("orthogonal", json!({"embedding": [0.0, 1.0, 0.0]})),
                    record("same", json!({"embedding": [1.0, 0.0, 0.0]})),
                ],
            )
            .await;
            let search = || Search::vector(vec![query, 0.0, 0.0]).top(10);
            let results = found(&documents, search()).await;
            let scores: Vec<_> = results.iter().map(|result| result.score).collect();
            near(&json!(scores), &expected, 1e-6);
            assert_eq!(ids(&results)[0], "same");
            assert!(
                results
                    .iter()
                    .all(|result| result.record.get("embedding").is_none())
            );
            let filtered = found(&documents, search().score_threshold(threshold)).await;
            assert_eq!(ids(&filtered), accepted);
            let page = search().score_threshold(threshold).skip(1).top(1);
            assert_eq!(ids(&found(&documents, page).await), accepted[1..]);
        })
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in POSTGRES_TEST_CONNECTION_STRING"]
async fn test_floating_vector_types_preserve_typed_roundtrips() {
    #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Floating {
        id: String,
        embedding: Option<Vec<f32>>,
    }
    for (element, storage) in [
        (Element::Float32, None),
        (Element::Float16, None),
        (Element::Float32, Some("halfvec")),
        (Element::Float16, Some("vector")),
    ] {
        with_database(|database| async move {
            let mut vector = Field::vector("embedding", 3).element(element);
            if let Some(storage) = storage {
                vector = vector.provider_option("postgres.vector_type", storage);
            }
            let definition = Definition::new([Field::key("id", FieldType::Text), vector]).unwrap();
            let floats = Collection::<Floating>::open(&database.store(), "floats", definition);
            let floats = floats.unwrap();
            floats.ensure_exists().await.unwrap();
            let (id, embedding) = ("one".to_owned(), Some(vec![0.1, 1.0, 0.0]));
            let options = UpsertOptions::keep_vectors();
            floats
                .upsert_with(&[Floating { id, embedding }], &options)
                .await
                .unwrap();
            let vectors = GetOptions::new().include_vectors();
            let records = floats.get_with(["one"], &vectors).await.unwrap();
            near(&json!(records[0].embedding), &[0.1, 1.0, 0.0], 1e-3);
            let search = Search::vector(vec![0.1_f32, 1.0, 0.0]).include_vectors();
            let results = floats
                .search(search)
                .await
                .unwrap()
                .collect()
                .await
                .unwrap();
            assert_eq!(results.len(), 1);
            assert_eq!(results[0].record, records[0]);
        })
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in POSTGRES_TEST_CONNECTION_STRING"]
async fn test_generation_selection_and_search_tool_params() {
    with_database(|database| async move {
        let shape = Shape {
            second_vector: true,
            ..Shape::default()
        };
        let embedder = Embedder::default();
        let documents = database
            .create(shape.definition())
            .await
            .with_embedder(embedder.clone());
        let one = record(
            "one",
            json!({"embedding": "generate", "secondary": [1.0, 0.0, 0.0]}),
        );
        let only = UpsertOptions::new().generate(Generate::Only(vec!["embedding".to_owned()]));
        documents.upsert_with(&[one], &only).await.unwrap();
        let vectors = GetOptions::new().include_vectors();
        let row = documents.get_with(["one"], &vectors).await.unwrap();
        assert_eq!(row[0]["embedding"], json!([0.0, 1.0, 0.0]));
        assert_eq!(row[0]["secondary"], json!([1.0, 0.0, 0.0]));
        assert_eq!(*embedder.0.lock().unwrap(), [["generate"]]);
        let two = record("two", json!({"embedding": "first", "secondary": "second"}));
        documents.upsert(&[two]).await.unwrap();
        assert_eq!(embedder.0.lock().unwrap()[1..], [["first"], ["second"]]);

        let text = Param::new("text", ParamType::Text.or_null())
            .default_value(Value::Null)
            .omit_if_null();
        let filter = Filter::eq("id", "one").and(Filter::contains_text("text", text));
        let tool = SearchTool::new(documents).filter(filter).build().unwrap();
        let arguments = object(json!({"query": "search", "text": null}));
        let answer = tool.invoke(arguments, <_>::default()).await.unwrap();
        let answer = format!("{answer:?}");
        assert!(
            answer.contains("one") && !answer.contains("two"),
            "{answer}"
        );
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in POSTGRES_TEST_CONNECTION_STRING"]
async fn test_thousand_records_two_1536_dimensional_vectors() {
    let vector = |first: f64, second: f64| {
        let mut vector = vec![0.0; 1536];
        (vector[0], vector[1]) = (first, second);
        vector
    };
    let test = with_database(|database| async move {
        let shape = Shape {
            dimensions: 1536,
            second_vector: true,
            ..Shape::default()
        };
        let documents = database.create(shape.definition()).await;
        let records: Vec<_> = (0..1000_i32)
            .map(|number| {
                let part = f64::from(number) / 1000.0;
                let changes = json!({
                    "number": number, "embedding": vector(1.0, part), "secondary": vector(part, 1.0),
                });
                record(number.to_string(), changes)
            })
            .collect();
        write(&documents, &records).await;
        assert_eq!(
            documents.list(List::new().top(1001)).await.unwrap().len(),
            1000
        );
        let vectors = GetOptions::new().include_vectors();
        let stored = documents
            .get_with(["0", "500", "999"], &vectors)
            .await
            .unwrap();
        near(&stored[1]["embedding"], &vector(1.0, 0.5), 1e-6);
        near(&stored[2]["secondary"], &vector(0.999, 1.0), 1e-6);
        let mut query = vec![0.0_f32; 1536];
        query[0] = 1.0;
        let search = Search::vector(query)
            .vector_field("embedding")
            .filter(Filter::gte("number", 900))
            .top(5)
            .score_threshold(0.4);
        let results = found(&documents, search).await;
        assert_eq!(ids(&results), ["900", "901", "902", "903", "904"]);
        documents
            .delete((0..1000).map(|number| number.to_string()))
            .await
            .unwrap();
        assert_eq!(
            documents.list(List::new()).await.unwrap(),
            Vec::<Value>::new()
        );
    });
    tokio::time::timeout(std::time::Duration::from_secs(120), test)
        .await
        .unwrap();
}
