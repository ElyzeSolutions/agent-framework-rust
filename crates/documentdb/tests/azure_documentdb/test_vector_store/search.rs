//! The pipeline of a search.

use agent_framework_types::{Error, ErrorKind};
use agent_framework_vectors::{Filter, IndexKind, Metric, Search};
use mongodb::bson::{Bson, Document, doc};
use serde_json::{Value, json};

use crate::fixtures::{Fields, cosmos_search, definition, find, last, near, page, pipeline, ready};
use crate::support::Trouble;

fn with(search: Search, options: &Value) -> Search {
    let options = options.as_object().unwrap().iter();
    options.fold(search, |search, (name, value)| {
        search.provider_option(name, value.clone())
    })
}

fn found(score: Option<Bson>) -> Document {
    let mut document = doc! {
        "_id": "one",
        "body": "Azure",
        "category": "database",
        "number": 1,
        "ratio": 1.0,
        "flag": true,
        "tags": [],
    };
    if let Some(score) = score {
        document.insert("_af_documentdb_score", score);
    }
    document
}

/// The error of a search with this answer.
async fn refused(score: Option<Bson>) -> Error {
    let (fake, table) = ready(definition()).await;
    fake.trouble("aggregate", Trouble::Answer(page(vec![found(score)])));
    find(&table, near()).await.unwrap_err()
}

#[tokio::test]
async fn test_search_pipeline_threshold_before_paging_and_vector_projection() {
    let (fake, table) = ready(definition()).await;
    let answer = page(vec![found(Some(Bson::Double(0.9)))]);
    fake.trouble("aggregate", Trouble::Answer(answer));
    let search = near()
        .filter(Filter::eq("category", "database"))
        .score_threshold(0.8)
        .top(2)
        .skip(1);
    let options = json!({ "k": 10, "n_probes": 1, "max_time_ms": 5000 });
    let results = table.search(with(search, &options)).await.unwrap();
    let pipeline = pipeline(&fake);
    let expected = doc! {
        "path": "contentVector",
        "vector": [1.0, 0.0, 0.0],
        "k": 10_i64,
        "nProbes": 1_i64,
        "filter": { "category": { "$eq": "database" } },
    };
    assert_eq!(cosmos_search(&fake), expected);
    let project = pipeline[1].get_document("$project").unwrap();
    let score = project.get_document("_af_documentdb_score").unwrap();
    assert_eq!(*score, doc! { "$meta": "searchScore" });
    assert!(!project.contains_key("contentVector"));
    let threshold = doc! { "$match": { "_af_documentdb_score": { "$gte": 0.8 } } };
    assert_eq!(pipeline[2], threshold);
    let rest = [doc! { "$skip": 1_i64 }, doc! { "$limit": 2_i64 }];
    assert_eq!(pipeline[3..], rest);
    let command = last(&fake, "aggregate");
    let limit = command.get("maxTimeMS").unwrap().to_string();
    assert_eq!(limit, "5000");
    let expected = json!({
        "candidate_window": 10,
        "distance_function": "DEFAULT",
        "index_kind": "ivf_flat",
        "metric": "COS",
        "score_threshold_direction": "minimum",
    });
    assert_eq!(json!(results.metadata), expected);
    let results = results.collect().await.unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].score, Some(0.9));
    assert_eq!(results[0].record["id"], "one");
}

#[tokio::test]
async fn test_euclidean_threshold_is_maximum_before_paging() {
    let fields = Fields {
        metric: Metric::EuclideanDistance,
        ..Fields::default()
    };
    let (fake, table) = ready(fields.build().unwrap()).await;
    let search = near().score_threshold(0.5).top(2).skip(1);
    let results = table.search(search).await.unwrap();
    let pipeline = pipeline(&fake);
    let threshold = doc! { "$match": { "_af_documentdb_score": { "$lte": 0.5 } } };
    assert_eq!(pipeline[2], threshold);
    let rest = [doc! { "$skip": 1_i64 }, doc! { "$limit": 2_i64 }];
    assert_eq!(pipeline[3..], rest);
    assert_eq!(results.metadata["metric"], "L2");
    assert_eq!(results.metadata["score_threshold_direction"], "maximum");
}

#[tokio::test]
async fn test_empty_search_results_are_supported() {
    let (_fake, table) = ready(definition()).await;
    assert_eq!(find(&table, near()).await.unwrap().len(), 0);
}

#[tokio::test]
async fn test_search_option_bounds_fail_before_io() {
    let (ivf, hnsw, disk) = (IndexKind::IvfFlat, IndexKind::Hnsw, IndexKind::DiskAnn);
    for (index, options) in [
        (ivf.clone(), json!({ "ef_search": 10 })),
        (ivf.clone(), json!({ "n_probes": 2 })),
        (ivf.clone(), json!({ "k": 2 })),
        (ivf, json!({ "max_time_ms": 0 })),
        (hnsw, json!({ "n_probes": 1 })),
        (disk.clone(), json!({ "ef_search": 40 })),
        (disk.clone(), json!({ "k": 1001 })),
        (disk.clone(), json!({ "k": 50, "l_search": 40 })),
        (disk, json!({ "l_search": 9 })),
    ] {
        let (fake, table) = ready(Fields::index(index).build().unwrap()).await;
        let error = find(&table, with(near().top(3), &options)).await;
        let kind = error.unwrap_err().kind();
        assert_eq!(kind, ErrorKind::InvalidValue, "{options}");
        assert_eq!(fake.seen().len(), 0);
    }
}

#[tokio::test]
async fn test_hnsw_and_diskann_search_options_use_service_names() {
    for (index, options, name, value) in [
        (IndexKind::Hnsw, json!({ "ef_search": 75 }), "efSearch", 75),
        (IndexKind::DiskAnn, json!({ "l_search": 80 }), "lSearch", 80),
        (IndexKind::DiskAnn, json!({}), "lSearch", 40),
        (IndexKind::DiskAnn, json!({ "k": 60 }), "lSearch", 60),
    ] {
        let (fake, table) = ready(Fields::index(index).build().unwrap()).await;
        find(&table, with(near(), &options)).await.unwrap();
        assert_eq!(cosmos_search(&fake).get_i64(name).unwrap(), value);
    }
}

#[tokio::test]
async fn test_invalid_search_result_is_reported_during_iteration() {
    let error = refused(None).await;
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert!(error.to_string().contains("score"), "{error}");
}

#[tokio::test]
async fn test_invalid_native_scores_rejected() {
    for score in [
        Bson::Boolean(true),
        Bson::Double(f64::NAN),
        Bson::Double(f64::INFINITY),
        Bson::String("0.5".to_owned()),
    ] {
        let error = refused(Some(score)).await;
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    }
}

/// The compiler refuses a threshold that is not a number.
#[tokio::test]
async fn test_score_threshold_requires_finite_number() {
    let (fake, table) = ready(definition()).await;
    for threshold in [f64::NAN, f64::INFINITY] {
        let error = find(&table, near().score_threshold(threshold)).await;
        assert_eq!(error.unwrap_err().kind(), ErrorKind::InvalidValue);
    }
    assert_eq!(fake.seen().len(), 0);
}
