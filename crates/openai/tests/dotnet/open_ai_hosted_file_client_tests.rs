//! `OpenAIHostedFileClientTests.cs`

use agent_framework_core::types::ErrorKind;
use agent_framework_media::FileData;
use agent_framework_media::files::{FileClient, FileInfo, FileOptions};
use agent_framework_openai::client::Environment;
use agent_framework_openai::media::OpenAiFileClient;
use agent_framework_testkit::{FakeTransport, HttpReply};
use http::StatusCode;
use serde_json::{Value, json};

use crate::media::{all, fields, files, sent_files};
use crate::requests::run;

fn file(id: &str, bytes: u64, at: u64, name: &str, purpose: &str) -> Value {
    json!({
        "id": id, "object": "file", "bytes": bytes, "created_at": at, "filename": name, "purpose": purpose,
    })
}

fn container_file(id: &str, path: &str) -> Value {
    json!({"id": id, "object": "container.file", "path": path})
}

fn answers(body: &Value) -> FakeTransport {
    FakeTransport::new().reply(HttpReply::json(body))
}

fn missing() -> FakeTransport {
    FakeTransport::new().reply(HttpReply::status(StatusCode::NOT_FOUND, "{}"))
}

/// Gives the facts of a file, and these bytes at the path of its content.
fn holds(facts: Value, bytes: &'static str) -> FakeTransport {
    let rule = move |request: &agent_framework_transport::TransportRequest| {
        if request.path.ends_with("/content") {
            HttpReply::status(StatusCode::OK, bytes)
        } else {
            HttpReply::json(&facts)
        }
    };
    FakeTransport::new().otherwise(HttpReply::decide(rule))
}

fn scoped() -> FileOptions {
    FileOptions::in_scope("ctr-123")
}

/// The file `mydata.jsonl` as the service describes it.
fn assert_is_known(file: &FileInfo, purpose: &str) {
    assert_eq!(file.id, "file-abc123");
    assert_eq!(file.name.as_deref(), Some("mydata.jsonl"));
    assert_eq!(file.purpose.as_deref(), Some(purpose));
    assert_eq!(file.size, Some(140));
    assert_eq!(
        file.created_at.as_deref(),
        Some("2021-02-18T19:43:05.000000Z")
    );
    assert_eq!(file.media_type.as_deref(), Some("application/x-ndjson"));
    assert!(!file.raw.is_empty());
}

fn assert_metadata(client: &OpenAiFileClient) {
    let info = client.info();
    assert_eq!(info.provider.as_deref(), Some("openai"));
    assert_eq!(info.url.as_deref(), Some("http://localhost/some/endpoint/"));
    assert_eq!(info.default_model, None);
}

#[test]
fn as_i_hosted_file_client_open_ai_client_produces_expected_metadata() {
    let builder = OpenAiFileClient::builder().environment(Environment::empty());
    let builder = builder
        .base_url("http://localhost/some/endpoint")
        .api_key("key");
    assert_metadata(&builder.build().unwrap());
}

#[test]
fn as_i_hosted_file_client_container_client_produces_expected_metadata() {
    let builder = OpenAiFileClient::builder().environment(Environment::empty());
    let builder = builder
        .base_url("http://localhost/some/endpoint")
        .api_key("key");
    assert_metadata(&builder.scope("ctr-123").build().unwrap());
}

#[test]
fn upload_default_purpose_sends_user_data() {
    let service = answers(&file(
        "file-abc123",
        140,
        1_613_677_385,
        "mydata.jsonl",
        "user_data",
    ));
    let data = FileData::new([1, 2, 3].as_slice());
    let result = run(files(&service).upload(data, FileOptions::default())).unwrap();
    assert_is_known(&result, "user_data");
    assert_eq!(service.paths(), ["POST files"]);
    let sent = &service.sent()[0];
    assert_eq!(fields(sent), [("purpose".into(), "user_data".into())]);
    assert_eq!(sent_files(sent)[0].bytes, [1, 2, 3]);
}

#[test]
fn upload_explicit_purpose_fine_tune_sends_fine_tune() {
    let service = answers(&file(
        "file-def456",
        200,
        1_613_677_400,
        "training.jsonl",
        "fine-tune",
    ));
    let data = FileData::new([1, 2, 3].as_slice());
    let upload = run(files(&service).upload(data, FileOptions::for_purpose("fine-tune")));
    let result = upload.unwrap();
    assert_eq!(result.id, "file-def456");
    assert_eq!(result.purpose.as_deref(), Some("fine-tune"));
    assert_eq!(
        fields(&service.sent()[0]),
        [("purpose".into(), "fine-tune".into())]
    );
}

#[test]
fn download_whitespace_file_id_throws() {
    let service = FakeTransport::new();
    let error = run(files(&service).download("   ", FileOptions::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(service.sent().is_empty());
}

#[test]
fn get_file_info_returns_correct_hosted_file() {
    let service = answers(&file(
        "file-abc123",
        140,
        1_613_677_385,
        "mydata.jsonl",
        "assistants",
    ));
    let found = run(files(&service).find("file-abc123", FileOptions::default()));
    assert_is_known(&found.unwrap().unwrap(), "assistants");
    assert_eq!(service.paths(), ["GET files/file-abc123"]);
    assert!(service.sent()[0].body.is_empty());
}

#[test]
fn get_file_info_not_found_returns_null() {
    let found = run(files(&missing()).find("file-nonexistent", FileOptions::default()));
    assert!(found.unwrap().is_none());
}

#[test]
fn get_file_info_whitespace_file_id_throws() {
    let service = FakeTransport::new();
    let error = run(files(&service).find("   ", FileOptions::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(service.sent().is_empty());
}

fn three_files() -> Value {
    json!({"object": "list", "data": [
        file("file-abc123", 140, 1_613_677_385, "a.jsonl", "assistants"),
        file("file-def456", 200, 1_613_677_400, "b.jsonl", "fine-tune"),
        file("file-ghi789", 300, 1_613_677_500, "c.jsonl", "assistants"),
    ]})
}

#[test]
fn list_files_returns_all_files() {
    let service = answers(&three_files());
    let list = run(all(files(&service).list(FileOptions::default()))).unwrap();
    assert_eq!(service.paths(), ["GET files"]);
    let facts = |file: &FileInfo| {
        assert_eq!(file.media_type.as_deref(), Some("application/x-ndjson"));
        assert!(!file.raw.is_empty());
        (
            file.id.clone(),
            file.name.clone().unwrap(),
            file.size.unwrap(),
            file.purpose.clone().unwrap(),
        )
    };
    let facts: Vec<_> = list.iter().map(facts).collect();
    let expected = [
        ("file-abc123", "a.jsonl", 140, "assistants"),
        ("file-def456", "b.jsonl", 200, "fine-tune"),
        ("file-ghi789", "c.jsonl", 300, "assistants"),
    ];
    let expected =
        expected.map(|(id, name, size, purpose)| (id.into(), name.into(), size, purpose.into()));
    assert_eq!(facts, expected);
}

/// The service can give more than the request asked for.
#[test]
fn list_files_with_limit_returns_limited_count() {
    let service = answers(&three_files());
    let options = FileOptions {
        limit: Some(2),
        ..FileOptions::default()
    };
    let list = run(all(files(&service).list(options))).unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(service.paths(), ["GET files?limit=2"]);
}

#[test]
fn list_files_with_purpose_filter() {
    let one = file("file-abc123", 140, 1_613_677_385, "a.jsonl", "assistants");
    let service = answers(&json!({"object": "list", "data": [one]}));
    let list = run(all(
        files(&service).list(FileOptions::for_purpose("assistants"))
    ))
    .unwrap();
    assert_eq!(service.paths(), ["GET files?purpose=assistants"]);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].purpose.as_deref(), Some("assistants"));
}

#[test]
fn delete_success_returns_true() {
    let service = answers(&json!({"id": "file-abc123", "object": "file", "deleted": true}));
    assert!(run(files(&service).delete("file-abc123", FileOptions::default())).unwrap());
    assert_eq!(service.paths(), ["DELETE files/file-abc123"]);
}

#[test]
fn delete_not_found_returns_false() {
    let service = missing();
    assert!(!run(files(&service).delete("file-nonexistent", FileOptions::default())).unwrap());
}

#[test]
fn delete_whitespace_file_id_throws() {
    let service = FakeTransport::new();
    let error = run(files(&service).delete("   ", FileOptions::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(service.sent().is_empty());
}

#[test]
fn download_returns_stream_with_media_type_and_file_name() {
    let facts = file("file-abc123", 13, 1_613_677_385, "hello.txt", "assistants");
    let service = holds(facts, "Hello, World!");
    let data = run(async {
        let download = files(&service)
            .download("file-abc123", FileOptions::default())
            .await?;
        assert_eq!(download.media_type.as_deref(), Some("text/plain"));
        assert_eq!(download.name.as_deref(), Some("hello.txt"));
        download.read(100).await
    });
    assert_eq!(&data.unwrap().bytes[..], b"Hello, World!");
    let paths = ["GET files/file-abc123", "GET files/file-abc123/content"];
    assert_eq!(service.paths(), paths);
}

#[test]
fn upload_with_scope_uses_container_api() {
    let service = answers(&container_file("cfile-abc", "uploads/data.csv"));
    let data = FileData::new([1, 2, 3].as_slice());
    let data = data.with_media_type("text/csv").with_name("data.csv");
    let result = run(files(&service).upload(data, scoped())).unwrap();
    assert_eq!(result.id, "cfile-abc");
    assert_eq!(result.name.as_deref(), Some("data.csv"));
    assert_eq!(result.media_type.as_deref(), Some("text/csv"));
    assert_eq!(result.scope.as_deref(), Some("ctr-123"));
    assert_eq!(service.paths(), ["POST containers/ctr-123/files"]);
    // A container has no purposes.
    assert_eq!(fields(&service.sent()[0]), []);
    let sent = sent_files(&service.sent()[0]);
    assert_eq!(sent[0].file_name.as_deref(), Some("data.csv"));
    assert_eq!(sent[0].media_type.as_deref(), Some("text/csv"));
}

#[test]
fn download_with_scope_uses_container_api() {
    let service = holds(
        container_file("cfile-1", "/uploads/data.txt"),
        "container content",
    );
    let data = run(async {
        let download = files(&service).download("cfile-1", scoped()).await?;
        assert_eq!(download.media_type.as_deref(), Some("text/plain"));
        assert_eq!(download.name.as_deref(), Some("data.txt"));
        download.read(100).await
    });
    assert_eq!(&data.unwrap().bytes[..], b"container content");
    assert_eq!(
        service.paths()[1],
        "GET containers/ctr-123/files/cfile-1/content"
    );
}

#[test]
fn get_file_info_with_scope_returns_container_file_info() {
    let service = answers(&container_file("cfile-1", "/path/to/report.pdf"));
    let found = run(files(&service).find("cfile-1", scoped()))
        .unwrap()
        .unwrap();
    assert_eq!(found.id, "cfile-1");
    assert_eq!(found.name.as_deref(), Some("report.pdf"));
    assert_eq!(found.media_type.as_deref(), Some("application/pdf"));
    assert_eq!(service.paths(), ["GET containers/ctr-123/files/cfile-1"]);
}

#[test]
fn get_file_info_with_scope_not_found_returns_null() {
    let found = run(files(&missing()).find("cfile-nonexistent", scoped()));
    assert!(found.unwrap().is_none());
}

#[test]
fn list_files_with_scope_returns_container_files() {
    let service = answers(&json!({
        "data": [container_file("cfile-1", "file1.txt"), container_file("cfile-2", "dir/file2.csv")],
        "object": "list", "has_more": false, "first_id": "cfile-1", "last_id": "cfile-2",
    }));
    let list = run(all(files(&service).list(scoped()))).unwrap();
    assert_eq!(service.paths(), ["GET containers/ctr-123/files"]);
    let [first, second] = list.as_slice() else {
        panic!("{list:?}");
    };
    assert_eq!(first.id, "cfile-1");
    assert_eq!(first.name.as_deref(), Some("file1.txt"));
    assert_eq!(first.media_type.as_deref(), Some("text/plain"));
    assert_eq!(second.id, "cfile-2");
    assert_eq!(second.name.as_deref(), Some("file2.csv"));
    assert_eq!(second.media_type.as_deref(), Some("text/csv"));
}

/// The service says only that it worked.
#[test]
fn delete_with_scope_success_returns_true() {
    let service = answers(&json!({}));
    assert!(run(files(&service).delete("cfile-1", scoped())).unwrap());
    assert_eq!(service.paths(), ["DELETE containers/ctr-123/files/cfile-1"]);
}

#[test]
fn delete_with_scope_not_found_returns_false() {
    assert!(!run(files(&missing()).delete("cfile-nonexistent", scoped())).unwrap());
}

#[test]
fn default_scope_is_used_when_no_scope_in_options() {
    let service = answers(&container_file("cfile-1", "test.txt"));
    let builder = OpenAiFileClient::builder().environment(Environment::empty());
    let builder = builder.transport(service.clone()).scope("default-ctr");
    let client = builder.build().unwrap();
    let found = run(client.find("cfile-1", FileOptions::default()));
    let found = found.unwrap().unwrap();
    assert_eq!(found.id, "cfile-1");
    assert_eq!(found.name.as_deref(), Some("test.txt"));
    assert_eq!(
        service.paths(),
        ["GET containers/default-ctr/files/cfile-1"]
    );
}
