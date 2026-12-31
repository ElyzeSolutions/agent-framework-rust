//! Search: thresholds, pages and wrong vectors.

use agent_framework_types::ErrorKind;
use agent_framework_vectors::{
    Collection, Definition, Element, Field, FieldType, Filter, InMemoryStore, Metric, Search,
    Vector,
};
use serde_json::json;

use super::{
    Document, collection_of, document_definition, documents, one, query, scored, two, wide_vector,
    write_json,
};
use crate::support::{assert_error, object};

/// Python says no in the search. Rust says it when the program opens the collection.
#[test]
fn test_unsupported_distance_is_rejected_independently_of_records() {
    let metric = Metric::Other("provider.unsupported".to_owned());
    let fields = [
        Field::key("id", FieldType::Text),
        Field::vector("vector", 2).metric(metric),
    ];
    let definition = Definition::new(fields).unwrap();
    let opened = Collection::<Document>::open(&InMemoryStore::new(), "records", definition);
    assert_error(
        opened.map(drop),
        ErrorKind::Unsupported,
        "provider.unsupported",
    );
}

#[tokio::test]
async fn test_in_memory_owns_filtering_and_thresholds_before_paging() {
    let cases = [
        (Metric::Default, 1.0),
        (Metric::CosineDistance, 1.0),
        (Metric::CosineSimilarity, 0.0),
    ];
    for (metric, threshold) in cases {
        let fields = [
            Field::data("category", FieldType::Text),
            wide_vector().metric(metric),
        ];
        let collection = collection_of(fields).await;
        let record = |id: &str, category: &str, vector: [f64; 2]| json!({"id": id, "category": category, "vector": vector});
        let records = [
            record("threshold-excluded", "keep", [-1.0, 0.0]),
            record("filter-excluded", "exclude", [1.0, 0.0]),
            record("best", "keep", [1.0, 0.0]),
            record("boundary", "keep", [0.0, 1.0]),
        ];
        write_json(&collection, records).await;
        let search = query()
            .filter(Filter::eq("category", "keep"))
            .score_threshold(threshold)
            .skip(1)
            .top(1);
        let results = collection.search(search.clone()).await.unwrap();
        assert_eq!(results.metadata["in_memory_total_count"], 2);
        let found = scored(&collection, search).await.unwrap();
        assert_eq!(found, [("boundary".to_owned(), threshold)]);
    }
}

#[tokio::test]
async fn test_in_memory_default_threshold_accepts_zero_distance() {
    let collection = collection_of([wide_vector()]).await;
    let search = query().score_threshold(0.0);
    let found = scored(&collection, search.clone()).await.unwrap();
    assert_eq!(found, []);
    let records = [
        json!({"id": "same", "vector": [1.0, 0.0]}),
        json!({"id": "different", "vector": [0.0, 1.0]}),
    ];
    write_json(&collection, records).await;
    let found = scored(&collection, search).await.unwrap();
    assert_eq!(found, [("same".to_owned(), 0.0)]);
}

#[tokio::test]
async fn test_in_memory_rejects_invalid_vectors() {
    let collection = documents(&[one(), two()]).await;
    let ask = |search: Search| {
        let collection = &collection;
        async move { collection.search(search).await.map(drop) }
    };
    assert_error(
        ask(Search::vector([1.0_f64])).await,
        ErrorKind::InvalidValue,
        "Query vector field 'vector' expects 2 dimensions; got 1",
    );
    assert_error(
        ask(Search::vector([0.0_f64, 0.0])).await,
        ErrorKind::InvalidValue,
        "zero-magnitude",
    );

    let bare = Document::new("no-vector", None);
    super::write(&collection, &[bare]).await.unwrap();
    let results = collection.search(query().top(10)).await.unwrap();
    let results = results.collect().await.unwrap();
    let ids: Vec<_> = results.iter().map(|found| &found.record.id).collect();
    assert_eq!(ids, ["one", "two"]);

    // Python stores such a list, and each search fails after that. Rust does not store it.
    let records = collection_of([wide_vector()]).await;
    let bad = object(json!({"id": "bad-vector", "vector": ["bad", 0.0]}));
    let written = super::write(&records, &[bad]).await;
    assert_error(written, ErrorKind::InvalidType, "'vector'");

    let fields = [
        Field::key("id", FieldType::Text),
        Field::vector("vector", 8).element(Element::Bit),
    ];
    let binary = Definition::new(fields).unwrap();
    let opened = Collection::<Document>::open(&InMemoryStore::new(), "binary", binary);
    assert_error(
        opened.map(drop),
        ErrorKind::InvalidValue,
        "type must be one of",
    );
}

/// Python also takes an object with `tolist`. The rule for the number of dimensions is the same for each vector.
#[tokio::test]
async fn test_in_memory_checks_normalized_array_query_dimensions() {
    for records in [vec![], vec![one(), two()]] {
        let collection = documents(&records).await;
        for dimensions in [1, 3] {
            let wrong = Vector::F64(vec![1.0; dimensions]);
            let refused = collection.search(Search::vector(wrong)).await;
            let message =
                format!("Query vector field 'vector' expects 2 dimensions; got {dimensions}");
            assert_error(refused.map(drop), ErrorKind::InvalidValue, &message);
        }
        let found = collection.search(Search::vector([1.0_f64, 1.0])).await;
        let found = found.unwrap().collect().await.unwrap();
        assert_eq!(found.len(), records.len());
    }
    assert_eq!(document_definition().vector(None).unwrap().1.dimensions, 2);
}
