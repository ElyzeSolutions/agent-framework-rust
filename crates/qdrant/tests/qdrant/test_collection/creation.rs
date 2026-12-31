//! Makes a collection, also when somebody else makes it at the same time.

use agent_framework_qdrant::QdrantStore;
use agent_framework_transport::TransportErrorKind;
use agent_framework_types::ErrorKind;
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::testing::{Answer, FakeService};
use agent_framework_vectors::{Definition, Field, FieldType, IndexKind, Metric};
use serde_json::{Value, json};

use crate::support::server::Server;
use crate::support::{definition, map, open, prepared, result, status};

fn exists(exists: bool) -> Answer {
    result(json!({ "exists": exists }))
}

fn failure(status: u16, text: &str) -> Answer {
    Answer::Json(status, json!({ "status": { "error": text } }))
}

const NOT_READY: &str = "Service internal error: 0 of 0 read operations failed";

/// The description of a collection that fits the definition of the tests.
async fn description() -> Value {
    let server = Server::new();
    let table = open(&server.service, "test", definition()).unwrap();
    table.ensure_exists().await.unwrap();
    let tables = server.tables.lock().unwrap();
    tables["test"].info.clone()
}

#[tokio::test]
async fn test_existing_collection_mismatch() {
    let server = Server::new();
    let body = json!({"vectors": {"dense_text": {"size": 4, "distance": "Dot"}}});
    server.create("test", &body);
    let table = open(&server.service, "test", definition()).unwrap();
    let error = table.ensure_exists().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("does not match"));
}

#[tokio::test]
async fn test_concurrent_collection_creation_validates_winning_schema() {
    for is_same in [true, false] {
        let server = Server::new();
        let table = |dimensions| {
            let fields = [
                Field::key("id", FieldType::Integer),
                Field::vector("v", dimensions),
            ];
            open(&server.service, "test", Definition::new(fields).unwrap()).unwrap()
        };
        let (first, second) = (table(2), table(if is_same { 2 } else { 3 }));
        let results = tokio::join!(first.ensure_exists(), second.ensure_exists());
        // Both saw that the collection was not there.
        assert_eq!(server.service.find("PUT", "collections/test").len(), 2);
        let results = [results.0, results.1];
        let mistakes: Vec<_> = results
            .iter()
            .filter_map(|one| one.as_ref().err())
            .collect();
        assert_eq!(mistakes.len(), usize::from(!is_same));
        for error in mistakes {
            assert_eq!(error.kind(), ErrorKind::InvalidValue);
            assert!(error.to_string().contains("does not match"));
        }
    }
}

/// Python also has the answer of the gRPC client. This store speaks REST only.
#[tokio::test]
async fn test_create_race_revalidates_existing_collection() {
    let info = result(description().await);
    let conflict = failure(409, "collection already exists");
    for answers in [
        vec![exists(false), conflict, info.clone()],
        vec![exists(false), result(json!(false)), exists(true), info],
    ] {
        let (service, table) = prepared(answers);
        table.ensure_exists().await.unwrap();
        assert_eq!(service.find("GET", "collections/test").len(), 1);
    }
}

#[tokio::test]
async fn test_create_errors_are_not_reconciled() {
    for (answer, expected) in [
        (failure(403, "not authorized"), Some(403)),
        (failure(500, "failed"), Some(500)),
        (failure(400, "invalid configuration"), Some(400)),
        (Answer::Broken(TransportErrorKind::Connect), None),
    ] {
        let (service, table) = prepared(vec![exists(false), answer]);
        let error = table.ensure_exists().await.unwrap_err();
        let kind = match expected {
            Some(403) => ErrorKind::IntegrationInvalidAuth,
            _ => ErrorKind::Integration,
        };
        assert_eq!(error.kind(), kind);
        assert_eq!(status(&error), expected);
        assert!(service.find("GET", "collections/test").is_empty());
    }
}

#[tokio::test]
async fn test_conflict_does_not_hide_missing_collection() {
    let missing = failure(404, "collection is absent");
    let conflict = failure(409, "already exists");
    let (_service, table) = prepared(vec![exists(false), conflict, missing]);
    let error = table.ensure_exists().await.unwrap_err();
    assert_eq!(status(&error), Some(404));
}

#[tokio::test(start_paused = true)]
async fn test_create_conflict_waits_for_readable_schema() {
    for fits in [true, false] {
        let mut info = description().await;
        if !fits {
            info["config"]["params"]["vectors"]["dense_text"]["size"] = json!(4);
        }
        let not_ready = || failure(500, NOT_READY);
        let conflict = failure(409, "exists");
        let answers = vec![
            exists(false),
            conflict,
            not_ready(),
            not_ready(),
            result(info),
        ];
        let (service, table) = prepared(answers);
        let made = table.ensure_exists().await;
        assert_eq!(made.is_ok(), fits);
        if let Err(error) = made {
            assert!(error.to_string().contains("does not match"));
        }
        assert_eq!(service.find("GET", "collections/test").len(), 3);
    }
}

#[tokio::test(start_paused = true)]
async fn test_collection_read_retries_are_bounded_and_specific() {
    for (conflict, code, text, reads) in [
        (true, 500, NOT_READY, 6),
        (false, 500, NOT_READY, 1),
        (true, 500, "unrelated server failure", 1),
        (true, 403, "not authorized", 1),
    ] {
        let mut answers = vec![exists(!conflict)];
        if conflict {
            answers.push(failure(409, "exists"));
        }
        answers.push(failure(code, text));
        let (service, table) = prepared(answers);
        let error = table.ensure_exists().await.unwrap_err();
        assert_eq!(status(&error), Some(code));
        assert_eq!(service.find("GET", "collections/test").len(), reads);
        let creates = service.find("PUT", "collections/test").len();
        assert_eq!(creates, usize::from(conflict));
    }
}

#[tokio::test]
async fn test_existing_vector_datatype_and_index_mismatch() {
    for (name, value) in [
        ("datatype", json!("uint8")),
        ("hnsw_config", json!({"m": 0})),
    ] {
        let server = Server::new();
        let mut vector = json!({"size": 3, "distance": "Dot"});
        vector[name] = value;
        server.create("test", &json!({"vectors": {"v": vector}}));
        let vector = Field::vector("v", 3)
            .metric(Metric::DotProduct)
            .index(IndexKind::Hnsw);
        let fields = [Field::key("id", FieldType::Integer), vector];
        let definition = Definition::new(fields).unwrap();
        let table = open(&server.service, "test", definition).unwrap();
        let error = table.ensure_exists().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.to_string().contains("does not"), "{error}");
    }
}

#[tokio::test]
async fn test_lifecycle_failed_responses_and_options() {
    let (_service, table) = prepared(vec![exists(false), result(json!(false)), exists(false)]);
    let error = table.ensure_exists().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(error.to_string().contains("did not create"));

    let answers = || vec![exists(true), result(json!(false))];
    let (_service, table) = prepared(answers());
    let error = table.ensure_deleted().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(error.to_string().contains("did not delete"));
    let store = QdrantStore::over(FakeService::in_order(answers()));
    let error = store
        .delete_collection("test", &map(json!({})))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("did not delete"));

    let service = FakeService::unused();
    let store = QdrantStore::over(service.clone());
    let options = map(json!({"timeout": 1}));
    let error = store.collection_exists("test", &options).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let table = open(&service, "test", definition()).unwrap();
    let options = map(json!({"vectors_config": {}}));
    let error = table.raw().ensure_exists(&options).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(service.seen().is_empty());
}
