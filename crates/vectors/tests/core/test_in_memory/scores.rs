//! How near two vectors are.

use agent_framework_types::{ErrorKind, Result};
use agent_framework_vectors::store::RawCollection;
use agent_framework_vectors::{Element, Field, Metric, Search, Vector};
use serde_json::json;

use super::{Document, collection_of, documents, query, scored, wide_vector, write_json};
use crate::support::{FakeStore, assert_error};

/// Python tests the private function. Here a collection has one record and gets one question.
async fn score(left: [f64; 2], right: [f64; 2], metric: Metric) -> Result<f64> {
    let collection = collection_of([wide_vector().metric(metric)]).await;
    write_json(&collection, [json!({"id": "one", "vector": right})]).await;
    let found = scored(&collection, Search::vector(left)).await?;
    Ok(found[0].1)
}

fn assert_near(actual: f64, expected: f64) {
    let limit = 1e-9 * expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() < limit,
        "{actual} is not {expected}"
    );
}

#[tokio::test]
async fn test_in_memory_distance_functions() {
    let cases = [
        (Metric::CosineSimilarity, (1.0, 0.0)),
        (Metric::CosineDistance, (0.0, 1.0)),
        (Metric::DotProduct, (1.0, 0.0)),
        (Metric::NegativeDotProduct, (-1.0, 0.0)),
        (Metric::EuclideanDistance, (0.0, 2.0_f64.sqrt())),
        (Metric::EuclideanSquaredDistance, (0.0, 2.0)),
        (Metric::Manhattan, (0.0, 2.0)),
        (Metric::Hamming, (0.0, 1.0)),
        (Metric::Default, (0.0, 1.0)),
    ];
    for (metric, (same, other)) in cases {
        let collection = collection_of([wide_vector().metric(metric.clone())]).await;
        let records = [
            json!({"id": "other", "vector": [0.0, 1.0]}),
            json!({"id": "same", "vector": [1.0, 0.0]}),
        ];
        write_json(&collection, records).await;
        let results = collection.search(query().top(2)).await.unwrap();
        assert_eq!(results.metadata["in_memory_total_count"], 2);
        let found = scored(&collection, query().top(2)).await.unwrap();
        let ids: Vec<_> = found.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["same", "other"], "{metric}");
        assert_near(found[0].1, same);
        assert_near(found[1].1, other);
    }
}

#[tokio::test]
async fn test_cosine_scoring_handles_extreme_finite_magnitudes() {
    for scale in [1e308, 1e-308, 5e-324] {
        let cases = [
            ([scale, 0.0], 1.0),
            ([0.0, scale], 0.0),
            ([-scale, 0.0], -1.0),
        ];
        for (right, similarity) in cases {
            let metrics = [
                (Metric::CosineSimilarity, similarity),
                (Metric::CosineDistance, 1.0 - similarity),
                (Metric::Default, 1.0 - similarity),
            ];
            for (metric, expected) in metrics {
                let actual = score([scale, 0.0], right, metric).await.unwrap();
                assert_near(actual, expected);
            }
        }
    }
}

#[tokio::test]
async fn test_large_opposing_vectors_are_not_misranked() {
    let records = [
        Document::new("opposed", [-1e308, 0.0]),
        Document::new("aligned", [1e308, 0.0]),
    ];
    let collection = documents(&records).await;
    let search = Search::vector([1e308, 0.0]).score_threshold(0.5);
    let results = collection.search(search).await.unwrap();
    let results = results.collect().await.unwrap();
    let ids: Vec<_> = results.iter().map(|found| &found.record.id).collect();
    assert_eq!(ids, ["aligned"]);
}

#[tokio::test]
async fn test_cosine_scales_each_vector_independently() {
    let cases = [
        ([1e-308, 1e-308], 1.0),
        ([-1e-308, -1e-308], -1.0),
        ([1e-308, -1e-308], 0.0),
    ];
    for (right, expected) in cases {
        let actual = score([1e308, 1e308], right, Metric::CosineSimilarity).await;
        assert_near(actual.unwrap(), expected);
    }
}

#[tokio::test]
async fn test_non_finite_score_reports_the_record_context() {
    let actual = score([1e308, 0.0], [1e308, 0.0], Metric::DotProduct).await;
    let Err(error) = &actual else {
        panic!("the score does not fit a number");
    };
    assert!(error.message().contains("Record 'one'"), "{error}");
    assert_error(actual, ErrorKind::InvalidValue, "non-finite score");
}

#[tokio::test]
async fn test_distance_functions_reject_non_finite_scores() {
    let cases = [
        (Metric::DotProduct, [1e308, 0.0], [1e308, 0.0]),
        (Metric::DotProduct, [1e308, 1e308], [1e308, -1e308]),
        (Metric::NegativeDotProduct, [1e308, 0.0], [1e308, 0.0]),
        (Metric::EuclideanDistance, [1e308, 0.0], [-1e308, 0.0]),
        (Metric::EuclideanSquaredDistance, [1e200, 0.0], [0.0, 0.0]),
        (Metric::Manhattan, [1e308, 0.0], [-1e308, 0.0]),
    ];
    for (metric, left, right) in cases {
        let actual = score(left, right, metric).await;
        assert_error(actual, ErrorKind::InvalidValue, "non-finite score");
    }
}

#[tokio::test]
async fn test_distance_functions_do_not_compute_unnecessary_squares() {
    let far = score([1e200, 0.0], [0.0, 0.0], Metric::EuclideanDistance).await;
    assert_eq!(far.unwrap(), 1e200);
    let different = score([1e308, 0.0], [-1e308, 0.0], Metric::Hamming).await;
    assert_eq!(different.unwrap(), 0.5);
}

#[tokio::test]
async fn test_hamming_scores_and_thresholds_use_mismatch_proportions() {
    let collection = collection_of([Field::vector("vector", 2).metric(Metric::Hamming)]).await;
    let records = [
        json!({"id": "same", "vector": [0, 0]}),
        json!({"id": "partial", "vector": [1, 0]}),
        json!({"id": "different", "vector": [1, 1]}),
    ];
    write_json(&collection, records).await;
    let search = Search::vector([0.0_f32, 0.0]).score_threshold(0.5);
    let found = scored(&collection, search).await.unwrap();
    assert_eq!(
        found,
        [("same".to_owned(), 0.0), ("partial".to_owned(), 0.5)]
    );
}

#[tokio::test]
async fn test_hamming_preserves_large_integer_coordinates() {
    let limit = 1_i64 << 53;
    let signed = |value: i64| Vector::I64(vec![value, 0]);
    let unsigned = |value: u64| Vector::U64(vec![value, 0]);
    let cases = [
        (Element::Int64, signed(limit), signed(limit + 1)),
        (Element::Int64, signed(-limit - 1), signed(-limit)),
        (Element::Uint64, unsigned(u64::MAX - 1), unsigned(u64::MAX)),
    ];
    for (element, coordinate, next) in cases {
        let vector = Field::vector("vector", 2);
        let vector = vector.element(element).metric(Metric::Hamming);
        let collection = collection_of([vector]).await;
        let records = [
            json!({"id": "different", "vector": next.to_json()}),
            json!({"id": "same", "vector": coordinate.to_json()}),
        ];
        write_json(&collection, records).await;
        let search = Search::vector(coordinate);
        let near = scored(&collection, search.clone().score_threshold(0.0)).await;
        assert_eq!(near.unwrap(), [("same".to_owned(), 0.0)]);
        let all = scored(&collection, search).await.unwrap();
        let expected = [("same".to_owned(), 0.0), ("different".to_owned(), 0.5)];
        assert_eq!(all, expected);
    }
}

/// The framework checks the query before. A store checks again, because its records can come from somewhere else.
#[tokio::test]
async fn test_in_memory_retains_pairwise_vector_length_check() {
    let fake = FakeStore::new();
    drop(fake.records().search(query()).await.unwrap());
    let mut request = fake.last_search();
    request.vector = Some([1.0, 0.0, 0.0].into());
    let collection = documents(&[Document::new("one", [1.0, 0.0])]).await;
    let raw: &dyn RawCollection = &**collection.raw();
    let refused = raw.search(request, &<_>::default()).await;
    assert_error(
        refused.map(drop),
        ErrorKind::InvalidValue,
        "Query and stored vectors must have the same length",
    );
}
