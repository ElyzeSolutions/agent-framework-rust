use agent_framework_types::ErrorKind;
use agent_framework_vectors::{Field, FieldType, Filter, GetOptions, Metric, Search, Vector};
use serde_json::json;

use crate::conftest::{
    Embedder, Folder, create, definition, execute, found, ids, open, record, small, write,
};

#[tokio::test]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn test_local_embeddings_are_generated_for_writes_and_value_search() {
    let folder = Folder::new();
    let store = folder.store("generated-vectors.duckdb");
    let embedder = Embedder::default();
    let documents = create(&store, definition()).await;
    let documents = documents.with_embedder(embedder.clone());
    let text = record("one", json!({"embedding": "a text of the record"}));
    documents.upsert(&[text]).await.unwrap();
    let vectors = GetOptions::new().include_vectors();
    let read = documents.get_with(["one"], &vectors).await.unwrap();
    assert_eq!(read[0]["embedding"], json!([1.0, 0.0, 0.0]));
    let results = found(&documents, Search::text("query text")).await;
    assert_eq!(ids(results.iter().map(|result| &result.record)), ["one"]);
    let calls = embedder.0.lock().unwrap().clone();
    let expected = [("a text of the record", Some(3)), ("query text", Some(3))];
    assert_eq!(calls, expected.map(|(text, size)| (text.to_owned(), size)));
}

#[tokio::test]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn test_search_selects_requested_vector_field() {
    let folder = Folder::new();
    let store = folder.store("two-vectors.duckdb");
    let fields = [Field::vector("primary", 3), Field::vector("secondary", 3)];
    let rows = create(&store, small("two_vectors", fields)).await;
    let records = [
        json!({"id": "a", "primary": [1, 0, 0], "secondary": [0, 1, 0]}),
        json!({"id": "b", "primary": [0, 1, 0], "secondary": [1, 0, 0]}),
    ];
    write(&rows, &records).await.unwrap();
    let search = || Search::vector(vec![1.0_f32, 0.0, 0.0]).top(1);
    let primary = found(&rows, search().vector_field("primary")).await;
    let secondary = search().vector_field("secondary").include_vectors();
    let secondary = found(&rows, secondary).await;
    assert_eq!(primary[0].record["id"], "a");
    assert_eq!(secondary[0].record["id"], "b");
    assert_eq!(secondary[0].record["primary"], json!([0.0, 1.0, 0.0]));
}

#[tokio::test]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn test_metric_ranking_threshold_filter_and_paging() {
    for (metric, first, threshold) in [
        (Metric::Default, 0.0, 0.1),
        (Metric::CosineDistance, 0.0, 0.1),
        (Metric::CosineSimilarity, 1.0, 0.5),
        (Metric::EuclideanDistance, 0.0, 0.1),
        (Metric::DotProduct, 1.0, 0.5),
        (Metric::NegativeDotProduct, -1.0, -0.5),
    ] {
        let folder = Folder::new();
        let store = folder.store("scores.duckdb");
        let fields = [
            Field::data("category", FieldType::Text),
            Field::vector("embedding", 3).metric(metric),
        ];
        let rows = create(&store, small("scores", fields)).await;
        let records = [
            json!({"id": "a", "category": "keep", "embedding": [1, 0, 0]}),
            json!({"id": "b", "category": "keep", "embedding": [0, 1, 0]}),
            json!({"id": "c", "category": "exclude", "embedding": [1, 0, 0]}),
            json!({"id": "d", "category": "keep", "embedding": null}),
        ];
        write(&rows, &records).await.unwrap();
        let search = || Search::vector(vec![1.0_f32, 0.0, 0.0]);
        let filtered = search().filter(Filter::eq("category", "keep"));
        let results = found(&rows, filtered.score_threshold(threshold)).await;
        assert_eq!(ids(results.iter().map(|result| &result.record)), ["a"]);
        assert!((results[0].score.unwrap() - first).abs() < 1e-6);
        let page = found(&rows, search().top(1).skip(1)).await;
        assert_eq!(page[0].record["id"], "c");
        let error = rows.search(search().score_threshold(f64::NAN)).await;
        assert!(error.unwrap_err().to_string().contains("finite"));
    }
}

#[tokio::test]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn test_zero_and_invalid_vectors_and_unavailable_search_types() {
    let folder = Folder::new();
    let store = folder.store("vectors.duckdb");
    let documents = create(&store, definition()).await;
    write(&documents, &[record("one", json!({}))])
        .await
        .unwrap();
    for vector in [
        Vector::F32(vec![0.0; 3]),
        Vector::F32(vec![1.0, f32::INFINITY, 0.0]),
        Vector::Other(json!("binary")),
    ] {
        let error = documents.search(Search::vector(vector)).await.unwrap_err();
        assert!(matches!(
            error.kind(),
            ErrorKind::InvalidValue | ErrorKind::InvalidType | ErrorKind::Unsupported
        ));
    }
    let short = [record("one", json!({"embedding": [1, 0]}))];
    let error = write(&documents, &short).await.unwrap_err();
    assert!(error.to_string().contains("dimensions"), "{error}");
    assert_eq!(documents.get(["one"]).await.unwrap().len(), 1);
    let vector = || Search::vector(vec![1.0_f32, 0.0, 0.0]);
    for (search, text) in [
        (Search::text("unembedded text"), "vector"),
        (Search::text("query").hybrid(), "hybrid"),
        (vector().hybrid().keyword_field("text"), "hybrid"),
        (vector().provider_option("exact", false), "exact"),
    ] {
        let error = documents.search(search).await.unwrap_err();
        assert!(error.to_string().contains(text), "{text}: {error}");
    }
}

#[tokio::test]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn test_existing_zero_cosine_vectors_are_skipped_without_failing_search() {
    let folder = Folder::new();
    let definition = || small("external_rows", [Field::vector("embedding", 3)]);
    let store = folder.store("external.duckdb");
    let rows = create(&store, definition()).await;
    let valid = json!({"id": "valid", "embedding": [1, 0, 0]});
    write(&rows, &[valid]).await.unwrap();
    store.close().await;
    let zero = "INSERT INTO external_rows VALUES ('zero', [0, 0, 0])";
    execute(&folder.path("external.duckdb"), zero);
    let rows = open(&folder.store("external.duckdb"), definition());
    let results = found(&rows, Search::vector(vec![1.0_f32, 0.0, 0.0])).await;
    assert_eq!(ids(results.iter().map(|result| &result.record)), ["valid"]);
}
