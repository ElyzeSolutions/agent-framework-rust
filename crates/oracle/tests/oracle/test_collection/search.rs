//! Searches.

use agent_framework_sql::testing::FakeDatabase;
use agent_framework_sql::{Row, SqlValue, Statement};
use agent_framework_types::ErrorKind;
use agent_framework_vectors::{Filter, List, Metric, Search, Vector};
use serde_json::json;

use crate::conftest::{Fields, documents, embedding, object, row};

fn near() -> Search {
    Search::vector(vec![1.0_f32, 0.0, 0.0])
}

fn found(distance: SqlValue) -> Row {
    let mut row = row("one", "Hello Oracle", 2, true);
    row.push(distance);
    row
}

/// The text has the distance once more than in Python: the server also leaves out a distance that is no number.
#[tokio::test]
async fn test_search_filter_threshold_and_paging_execute_in_database() {
    let database = FakeDatabase::with_rows(vec![found(0.05.into())]);
    let search = near()
        .filter(Filter::contains_text("text", "%_"))
        .score_threshold(0.1)
        .top(1)
        .skip(2);
    let results = documents(&database).search(search).await.unwrap();
    let metadata = json!({"distance_function": "DEFAULT", "approximate": false});
    assert_eq!(results.metadata, object(metadata));
    let results = results.collect().await.unwrap();
    assert_eq!(results.len(), 1);
    let expected = json!({"id": "one", "text": "Hello Oracle", "number": 2, "flag": true});
    assert_eq!(results[0].record, expected);
    assert_eq!(results[0].score, Some(0.05));
    let Statement { text, values } = database.last();
    let distance = "VECTOR_DISTANCE(t.\"dense vector\", :1, COSINE)";
    assert!(text.contains(&format!("{distance} IS NOT NAN")), "{text}");
    let place = |part: &str| text.find(part).unwrap_or_else(|| panic!("{part}: {text}"));
    let limit = place(&format!("{distance} <= :"));
    assert!(limit < place("ORDER BY") && place("ORDER BY") < place("OFFSET :"));
    let (columns, _) = text.split_once(" FROM ").unwrap();
    // Only the distance reads the vector.
    assert_eq!(columns.matches("dense vector").count(), 1, "{columns}");
    assert_eq!(
        values[0],
        SqlValue::Vector(Vector::F32(vec![1.0, 0.0, 0.0]))
    );
    let rest: [SqlValue; 4] = ["%!%!_%".into(), 0.1.into(), 1.into(), 2.into()];
    assert_eq!(values[1..], rest);
}

/// The store makes the score of the distance itself, so the text has only the distance.
#[tokio::test]
async fn test_metric_score_and_threshold_units() {
    for (metric, name, distance, threshold, cutoff) in [
        (Metric::CosineSimilarity, "COSINE", 0.2, 0.8, 0.2),
        (Metric::DotProduct, "DOT", -0.8, 0.8, -0.8),
        (Metric::EuclideanDistance, "EUCLIDEAN", 0.2, 0.2, 0.2),
        (Metric::NegativeDotProduct, "DOT", -0.8, -0.8, -0.8),
    ] {
        let database = FakeDatabase::with_rows(vec![found(distance.into())]);
        let fields = Fields {
            embedding: embedding(3).metric(metric),
            ..Fields::default()
        };
        let search = near().score_threshold(threshold);
        let results = fields.open(&database).search(search).await.unwrap();
        let results = results.collect().await.unwrap();
        assert!((results[0].score.unwrap() - threshold).abs() < 1e-9);
        let Statement { text, values } = database.last();
        assert!(text.contains(&format!(", :1, {name})")), "{text}");
        assert!(matches!(values[1], SqlValue::Float(limit) if (limit - cutoff).abs() < 1e-9));
    }
}

#[tokio::test]
async fn test_invalid_search_modes_and_bad_thresholds_fail_without_io() {
    let database = FakeDatabase::default();
    let documents = documents(&database);
    let vector = vec![1.0_f32, 0.0, 0.0];
    for search in [
        Search::text("text").with_vector(vector).hybrid(),
        // Without a client that makes vectors, a text alone cannot find something.
        Search::text("text"),
        near().provider_option("exact", true),
        near().score_threshold(f64::NAN),
        near().score_threshold(f64::INFINITY),
    ] {
        let kind = documents.search(search).await.err().unwrap().kind();
        let refused = matches!(kind, ErrorKind::Unsupported | ErrorKind::InvalidValue);
        assert!(refused, "{kind:?}");
    }
    assert_eq!(database.events(), Vec::new());
}

#[tokio::test]
async fn test_invalid_search_response_is_reported() {
    let distances = [SqlValue::Null, f64::NAN.into()];
    let rows = distances.map(|distance| (found(distance), true, "non-finite"));
    let mut wide = row("one", "text", 1, true);
    wide[2] = SqlValue::Float(9_223_372_036_854_775_808.0);
    let lists = [
        (vec!["one".into()], false, "column count"),
        (wide, false, "'number'"),
    ];
    for (row, is_search, expected) in rows.into_iter().chain(lists) {
        let database = FakeDatabase::with_rows(vec![row]);
        let documents = documents(&database);
        let error = if is_search {
            match documents.search(near()).await {
                Ok(results) => results.collect().await.err().unwrap(),
                Err(error) => error,
            }
        } else {
            documents.list(List::new()).await.unwrap_err()
        };
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
        assert!(error.to_string().contains(expected), "{error}");
    }
    let largest = FakeDatabase::with_rows(vec![row("one", "text", i64::MAX, true)]);
    let read = documents(&largest).list(List::new()).await.unwrap();
    assert_eq!(read[0]["number"], i64::MAX);
}
