//! `FoundryChatClientVectorStoreTests.cs`: files and vector stores of a project.

use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_foundry::files::{FilePurpose, VectorStoreOptions, VectorStoreStatus};
use agent_framework_foundry::{FoundryChatClient, FoundryProject};
use http::Method;
use serde_json::json;

use crate::agents::builder;
use crate::requests::run;
use crate::stores::{NO_FILES, Shelf, files};

/// The project of a client for a model.
fn of_model(shelf: &Shelf) -> FoundryProject {
    let client = FoundryChatClient::builder().model("gpt-4o-mini");
    let client = client.project(shelf.project()).build().unwrap();
    client.project().clone()
}

/// The project of a client for an agent.
fn of_agent(shelf: &Shelf) -> FoundryProject {
    let client = builder().project(shelf.project()).agent_name("agent-name");
    client.build().unwrap().project().clone()
}

fn uploads(project: &FoundryProject, shelf: &Shelf) {
    let (_folder, paths) = files(&["hello world"]);
    let file = run(project.upload_file(&paths[0], FilePurpose::Assistants)).unwrap();
    assert_eq!(file.id, "file_1");
    let requests = shelf.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "openai/v1/files");
    let body = String::from_utf8(requests[0].body.to_vec()).unwrap();
    assert!(body.contains("hello world"), "{body}");
    assert!(body.contains("\r\n\r\nassistants\r\n"), "{body}");
}

#[test]
fn upload_file_async_mode1_uploads_via_project_open_ai_client_async() {
    let shelf = Shelf::default();
    uploads(&of_model(&shelf), &shelf);
}

#[test]
fn upload_file_async_mode2_uploads_via_project_open_ai_client_async() {
    let shelf = Shelf::default();
    uploads(&of_agent(&shelf), &shelf);
}

#[test]
fn upload_file_async_file_not_found_throws_file_not_found_exception_async() {
    let shelf = Shelf::default();
    let (folder, _) = files(&[]);
    let missing = folder.path().join("missing.txt");
    let error = run(shelf
        .project()
        .upload_file(&missing, FilePurpose::Assistants));
    let error = error.unwrap_err();
    assert!(error.message().contains("missing.txt"), "{error}");
    let cause = error.downcast_ref::<std::io::Error>().unwrap();
    assert_eq!(cause.kind(), std::io::ErrorKind::NotFound);
    assert_eq!(shelf.lines(), NO_FILES);
}

fn deletes_file(project: &FoundryProject, shelf: &Shelf) {
    run(project.delete_file("file_abc")).unwrap();
    assert_eq!(shelf.lines(), ["DELETE files/file_abc"]);
}

#[test]
fn delete_file_async_mode1_calls_delete_on_file_client_async() {
    let shelf = Shelf::default();
    deletes_file(&of_model(&shelf), &shelf);
}

#[test]
fn delete_file_async_mode2_calls_delete_on_file_client_async() {
    let shelf = Shelf::default();
    deletes_file(&of_agent(&shelf), &shelf);
}

#[test]
fn delete_file_async_empty_id_throws_argument_exception_async() {
    let shelf = Shelf::default();
    // A path with dots would delete something else.
    for id in ["", " ", ".", ".."] {
        let error = run(shelf.project().delete_file(id)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        run(shelf.project().delete_vector_store(id)).unwrap_err();
    }
    assert_eq!(shelf.lines(), NO_FILES);
}

#[test]
fn create_vector_store_async_uploads_then_creates_with_file_ids_returns_vector_store_async() {
    let shelf = Shelf::default();
    let (_folder, paths) = files(&["alpha", "beta"]);
    let options = VectorStoreOptions::default();
    let store = of_model(&shelf);
    let store = run(store.create_vector_store("knowledge-base", &paths, &options)).unwrap();
    assert_eq!(store.id, "vs_abc");
    let lines = ["POST files", "POST files", "POST vector_stores"];
    assert_eq!(shelf.lines(), lines);
    let expected = json!({"name": "knowledge-base", "file_ids": ["file_1", "file_2"]});
    assert_eq!(shelf.made(), expected);
}

#[test]
fn create_vector_store_async_with_expires_after_serializes_last_active_at_anchor_async() {
    let day = 24 * 60 * 60;
    for (seconds, days) in [(7 * day, 7), (day + 1, 2)] {
        let shelf = Shelf::default();
        let options = VectorStoreOptions {
            expires_after: Some(Duration::from_secs(seconds)),
            ..VectorStoreOptions::default()
        };
        run(shelf.project().create_vector_store("x", NO_FILES, &options)).unwrap();
        let expected = json!({"anchor": "last_active_at", "days": days});
        assert_eq!(shelf.made()["expires_after"], expected);
    }
}

#[test]
fn create_vector_store_async_with_null_expires_after_omits_expiration_policy_async() {
    let shelf = Shelf::default();
    let options = VectorStoreOptions::default();
    run(shelf.project().create_vector_store("x", NO_FILES, &options)).unwrap();
    assert_eq!(shelf.made(), json!({"name": "x"}));
}

#[test]
fn create_vector_store_async_polls_until_store_leaves_in_progress_async() {
    let working = "in_progress";
    let shelf = Shelf::with_states(&[working, working, working, "completed"]);
    let options = VectorStoreOptions::default();
    let store = run(shelf.project().create_vector_store("x", NO_FILES, &options)).unwrap();
    assert_eq!(store.status, VectorStoreStatus::Completed);
    let question = "GET vector_stores/vs_abc";
    assert_eq!(
        shelf.lines(),
        ["POST vector_stores", question, question, question]
    );
}

#[test]
fn create_vector_store_async_polling_timeout_throws_timeout_exception_async() {
    let shelf = Shelf::with_states(&["in_progress"]);
    let options = VectorStoreOptions {
        limit: Duration::from_millis(300),
        ..VectorStoreOptions::default()
    };
    let error = run(shelf.project().create_vector_store("x", NO_FILES, &options)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TimedOut);
    let text = error.message();
    assert!(
        text.contains("vs_abc") && text.contains("in-progress"),
        "{text}"
    );
}

/// The error of a store with files of which the upload with this number fails.
fn fails_at(shelf: &Shelf, texts: &[&str]) -> Error {
    let (_folder, paths) = files(texts);
    let options = VectorStoreOptions::default();
    let project = shelf.project();
    run(project.create_vector_store("knowledge-base", &paths, &options)).unwrap_err()
}

#[test]
fn create_vector_store_async_mid_upload_failure_deletes_already_uploaded_files_async() {
    let shelf = Shelf::default().refuse(Method::POST, "files", 3);
    let error = fails_at(&shelf, &["a", "b", "c", "d", "e"]);
    assert!(error.message().contains("refused POST files 3"), "{error}");
    let upload = "POST files";
    assert_eq!(
        shelf.lines(),
        [
            upload,
            upload,
            upload,
            "DELETE files/file_2",
            "DELETE files/file_1"
        ]
    );
}

#[test]
fn create_vector_store_async_mid_upload_failure_cleanup_swallows_delete_errors_async() {
    let shelf = Shelf::default().refuse(Method::POST, "files", 2);
    let shelf = shelf.refuse(Method::DELETE, "files", 0);
    let error = fails_at(&shelf, &["a", "b"]);
    let text = error.message();
    assert!(text.contains("refused POST files 2"), "{text}");
    assert!(!text.contains("DELETE"), "{text}");
}

fn deletes_store(project: &FoundryProject, shelf: &Shelf) {
    run(project.delete_vector_store("vs_abc")).unwrap();
    assert_eq!(shelf.lines(), ["DELETE vector_stores/vs_abc"]);
    let request = &shelf.requests()[0];
    assert_eq!(request.headers["openai-beta"], "assistants=v2");
}

#[test]
fn delete_vector_store_async_mode1_calls_delete_async() {
    let shelf = Shelf::default();
    deletes_store(&of_model(&shelf), &shelf);
}

#[test]
fn delete_vector_store_async_mode2_calls_delete_async() {
    let shelf = Shelf::default();
    deletes_store(&of_agent(&shelf), &shelf);
}

#[test]
fn upload_file_async_mode3_uploads_via_materialized_project_client_async() {
    let shelf = Shelf::default();
    let address = "https://example.com/api/projects/p/agents/a/endpoint/protocols/openai";
    let client = builder().project(shelf.project()).agent_endpoint(address);
    // The files belong to the project and not to the address of the agent.
    uploads(client.build().unwrap().project(), &shelf);
}
