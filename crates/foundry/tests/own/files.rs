//! Files and vector stores when something goes wrong.

use agent_framework_core::telemetry::FreshProcess;
use std::time::Duration;

use agent_framework_core::types::ErrorKind;
use agent_framework_foundry::files::{FilePurpose, VectorStoreOptions};
use agent_framework_testkit::Logs;
use http::{Method, StatusCode};
use serde_json::json;
use tokio::time::{sleep, timeout};

use crate::foundry::{given, own};
use crate::requests::{Service, run};
use crate::stores::{NO_FILES, Shelf, files, store};

#[test]
fn a_name_cannot_add_a_line_to_the_form() {
    let shelf = Shelf::default();
    let name = "a\"\r\nX: y\r\n\r\nb.txt";
    let project = shelf.project();
    run(project.upload_bytes(name, b"text", FilePurpose::UserData)).unwrap();
    let body = String::from_utf8(shelf.requests()[0].body.to_vec()).unwrap();
    assert!(
        body.contains("filename=\"a%22%0D%0AX: y%0D%0A%0D%0Ab.txt\"\r\n"),
        "{body}"
    );
    assert!(body.contains("\r\n\r\nuser_data\r\n"), "{body}");
    run(project.upload_bytes(" ", b"text", FilePurpose::UserData)).unwrap_err();
}

#[test]
fn a_file_goes_up_byte_by_byte() {
    let shelf = Shelf::default();
    let content = [0, 13, 10, 45, 45, 255];
    run(shelf
        .project()
        .upload_bytes("a.bin", &content, FilePurpose::Vision))
    .unwrap();
    let request = &shelf.requests()[0];
    let kind = request.headers["content-type"].to_str().unwrap();
    let boundary = kind
        .strip_prefix("multipart/form-data; boundary=")
        .unwrap()
        .to_owned();
    let end = format!("\r\n--{boundary}--\r\n");
    let body = request.body.strip_suffix(end.as_bytes()).unwrap();
    let text = "Content-Type: application/octet-stream\r\n\r\n".as_bytes();
    let place = body.windows(text.len()).position(|it| it == text).unwrap();
    assert_eq!(body[place + text.len()..], content);
}

#[test]
fn a_refused_store_deletes_its_files() {
    let shelf = Shelf::default().refuse(Method::POST, "vector_stores", 1);
    let (_folder, paths) = files(&["a"]);
    let options = VectorStoreOptions::default();
    let error = run(shelf.project().create_vector_store("x", &paths, &options));
    let error = error.unwrap_err();
    assert!(error.message().contains("refused POST vector_stores"));
    assert_eq!(shelf.lines().pop().unwrap(), "DELETE files/file_1");
}

/// The upload of the second file never ends.
#[test]
fn a_stopped_call_deletes_its_files() {
    let shelf = Shelf::default().hang(Method::POST, "files", 2);
    let (_folder, paths) = files(&["a", "b"]);
    let options = VectorStoreOptions::default();
    let project = shelf.project();
    run(async {
        let made = project.create_vector_store("x", &paths, &options);
        timeout(Duration::from_millis(200), made).await.unwrap_err();
        while shelf.lines().len() < 3 {
            sleep(Duration::from_millis(5)).await;
        }
    });
    let expected = ["POST files", "POST files", "DELETE files/file_1"];
    assert_eq!(shelf.lines(), expected);
}

#[test]
fn a_store_whose_state_is_not_known_stays_and_the_error_has_its_id() {
    let shelf = Shelf::with_states(&["in_progress"]).refuse(Method::GET, "vector_stores", 1);
    let (_folder, paths) = files(&["a"]);
    let options = VectorStoreOptions::default();
    let error = run(shelf.project().create_vector_store("x", &paths, &options));
    let error = error.unwrap_err();
    assert!(error.message().contains("'vs_abc' exists"), "{error}");
    assert!(!shelf.lines().iter().any(|line| line.starts_with("DELETE")));
}

#[test]
fn files_that_the_service_could_not_read_are_in_the_answer_and_in_the_log() {
    let mut made = store("completed");
    made["file_counts"]["failed"] = json!(2);
    made["status"] = json!("a_new_status");
    let service = Service::with(StatusCode::OK, &made);
    let logs = Logs::start();
    let options = VectorStoreOptions::default();
    let store = run(given(&service).create_vector_store("x", NO_FILES, &options)).unwrap();
    assert_eq!(store.file_counts.failed, 2);
    assert_eq!(logs.warnings().len(), 1);
}

#[test]
fn an_answer_without_an_id_is_an_error() {
    for answer in [json!({}), json!({"id": ""}), json!({"id": null})] {
        let service = Service::with(StatusCode::OK, &answer);
        let project = given(&service);
        let error = run(project.upload_bytes("a", b"a", FilePurpose::Evals)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    }
}

#[test]
fn a_thing_that_is_not_deleted_is_an_error() {
    let answer = json!({"id": "file_1", "deleted": false});
    let service = Service::with(StatusCode::OK, &answer);
    let error = run(given(&service).delete_file("file_1")).unwrap_err();
    assert!(error.message().contains("file_1"), "{error}");
}

#[test]
fn a_file_counts_as_a_use_of_the_chat_client() {
    let process = FreshProcess::start();
    let project = own(&Service::new()).build().unwrap();
    run(project.delete_file("a/b")).unwrap();
    assert_eq!(process.token().as_deref(), Some("v1.1000000000000"));
}

#[test]
fn a_very_long_time_is_no_problem() {
    let shelf = Shelf::default();
    let options = VectorStoreOptions {
        expires_after: Some(Duration::MAX),
        limit: Duration::MAX,
    };
    run(shelf.project().create_vector_store("x", NO_FILES, &options)).unwrap();
    let days = shelf.made()["expires_after"]["days"].as_u64().unwrap();
    assert_eq!(days, u64::MAX.div_ceil(24 * 60 * 60));
}
