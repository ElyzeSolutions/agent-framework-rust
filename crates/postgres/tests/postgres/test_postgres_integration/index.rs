use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::{
    Collection, Filter, GetOptions, IndexKind, Metric, Search, UpsertOptions,
};
use serde_json::{Value, json};

use super::{found, ids, with_database, write};
use crate::conftest::{Shape, record};

fn hundred() -> Vec<Value> {
    let one = |number: i32| {
        let vector = [1.0, f64::from(number) / 100.0, 0.0];
        record(
            number.to_string(),
            json!({"number": number, "embedding": vector}),
        )
    };
    (0..100).map(one).collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in POSTGRES_TEST_CONNECTION_STRING"]
async fn test_ann_indexes_creation_filtered_query_and_exact_override() {
    let graph = vec![
        ("postgres.m", json!(8)),
        ("postgres.ef_construction", json!(32)),
    ];
    for (index, options) in [
        (IndexKind::Hnsw, graph),
        (IndexKind::IvfFlat, vec![("postgres.lists", json!(1))]),
        (
            IndexKind::Hnsw,
            vec![("postgres.vector_type", json!("halfvec"))],
        ),
    ] {
        with_database(|database| async move {
            let is_half = options[0].1 == "halfvec";
            let shape = Shape {
                index: index.clone(),
                options,
                ..Shape::default()
            };
            let store = database.store();
            let documents = Collection::<Value>::open(&store, None, shape.definition()).unwrap();
            if index == IndexKind::IvfFlat {
                let error = documents.ensure_exists().await.unwrap_err();
                assert_eq!(error.kind(), ErrorKind::InvalidValue);
                assert!(!documents.exists().await.unwrap());
                let only = JsonMap::from_iter([("create_indexes".to_owned(), json!(false))]);
                documents.raw().ensure_exists(&only).await.unwrap();
            } else {
                documents.ensure_exists().await.unwrap();
            }
            write(&documents, &hundred()).await;
            documents.ensure_exists().await.unwrap();
            let query = "SELECT indexdef FROM pg_indexes WHERE schemaname = $1";
            let indexes = database
                .admin
                .query(query, &[&database.schema])
                .await
                .unwrap();
            let kind = if index == IndexKind::Hnsw {
                "USING hnsw"
            } else {
                "USING ivfflat"
            };
            assert!(
                indexes
                    .iter()
                    .any(|row| row.get::<_, String>(0).contains(kind))
            );
            if is_half {
                let vectors = GetOptions::new().include_vectors();
                let first = documents.get_with(["0"], &vectors).await.unwrap();
                assert_eq!(first[0]["embedding"], json!([1.0, 0.0, 0.0]));
            }
            let search = || {
                let search = Search::vector(vec![1.0_f32, 0.0, 0.0]);
                search.filter(Filter::gte("number", 90)).top(3)
            };
            let effort = match index {
                IndexKind::Hnsw => ("hnsw_ef_search", 100),
                _ => ("ivfflat_probes", 1),
            };
            let near = || search().provider_option(effort.0, effort.1);
            for (search, approximate) in [
                (near(), true),
                (near().provider_option("exact", false), true),
                (search().provider_option("exact", true), false),
            ] {
                let results = documents.search(search).await.unwrap();
                assert_eq!(results.metadata["approximate"], approximate);
                let results = results.collect().await.unwrap();
                assert_eq!(ids(&results), ["90", "91", "92"]);
            }
        })
        .await;
    }
}

/// The settings of a search end with it, and the server takes the index for the text of the statement.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in POSTGRES_TEST_CONNECTION_STRING"]
async fn test_ann_sql_uses_index_and_restores_callers_settings() {
    for (metric, operator) in [
        (Metric::CosineSimilarity, "<=>"),
        (Metric::DotProduct, "<#>"),
        (Metric::EuclideanDistance, "<->"),
    ] {
        with_database(|database| async move {
            let shape = Shape { index: IndexKind::Hnsw, metric, ..Shape::default() };
            let documents = database.create(shape.definition()).await;
            let options = UpsertOptions::keep_vectors();
            documents.upsert_with(&hundred(), &options).await.unwrap();
            let search = Search::vector(vec![1.0_f32, 0.0, 0.0]).score_threshold(0.5);
            let results = found(&documents, search.provider_option("hnsw_ef_search", 100)).await;
            assert_eq!(results.len(), 3);
            // The text that `an_approximate_search_has_the_form_that_the_index_needs` checks.
            let explain = format!(
                "SET enable_seqscan = off; EXPLAIN SELECT t.\"record_id\" FROM {}.documents t WHERE t.\"dense vector\" IS NOT NULL \
                 AND (TRUE) AND (t.\"dense vector\" {operator} '[1,0,0]'::vector) < 'Infinity'::double precision \
                 ORDER BY (t.\"dense vector\" {operator} '[1,0,0]'::vector) ASC LIMIT 3 OFFSET 0",
                database.schema
            );
            let plan = database.admin.simple_query(&explain).await.unwrap();
            assert!(format!("{plan:?}").contains("Index Scan using af_vector_"), "{plan:?}");
        })
        .await;
    }
}
