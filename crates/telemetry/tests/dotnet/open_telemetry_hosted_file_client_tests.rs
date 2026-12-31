//! `Files/OpenTelemetryHostedFileClientTests.cs`

use agent_framework_core::telemetry::metrics::FILES_DURATION;
use agent_framework_core::telemetry::{Telemetry, names};
use agent_framework_media::files::{FileInfo, FileOptions};
use agent_framework_media::{FileData, ServiceInfo};
use agent_framework_testkit::{Recorder, Recording, SpanRecord};
use futures_util::StreamExt as _;
use serde_json::json;

use crate::media::{Fake, broken, call, files};
use crate::support::record;

fn options(telemetry: &Telemetry, scope: &str) -> FileOptions {
    FileOptions {
        purpose: Some("assistants".to_owned()),
        call: call(telemetry),
        ..FileOptions::in_scope(scope)
    }
}

fn file() -> FileData {
    FileData {
        bytes: vec![1, 2, 3].into(),
        media_type: Some("text/plain".to_owned()),
        name: Some("test.txt".to_owned()),
    }
}

fn info(id: &str) -> FileInfo {
    FileInfo {
        name: Some("report.pdf".to_owned()),
        size: Some(2048),
        ..FileInfo::new(id)
    }
}

/// What each request tells. The measurement has no id and no name.
fn request(recording: &Recording, name: &str, scope: &str) -> SpanRecord {
    let span = recording.span(name);
    let get = |name| span.get(name).unwrap();
    assert_eq!(get("otel.kind"), "client");
    assert_eq!(get("files.operation.name"), name);
    assert_eq!(get("files.provider.name"), "testservice");
    assert_eq!(get(names::SERVER_ADDRESS), "localhost");
    assert_eq!(get(names::SERVER_PORT), "12345");
    assert_eq!(get("files.scope"), scope);
    assert!(span.is_closed && !span.is_error());
    let measured = recording.measured(&FILES_DURATION);
    let [measured] = measured.as_slice() else {
        panic!("one time in {measured:?}");
    };
    let told = [
        "files.operation.name",
        "files.provider.name",
        names::SERVER_ADDRESS,
        names::SERVER_PORT,
    ];
    assert_eq!(measured.names(), told);
    span
}

/// The size is the one of the bytes that were sent.
#[tokio::test]
async fn upload_async_traces_expected_data() {
    for is_sensitive in [false, true] {
        let (recording, telemetry) = record(is_sensitive);
        let client = files(Fake::new([Ok(FileInfo::new("file-abc"))]));
        let options = options(&telemetry, "container-1");
        client.upload(file(), options).await.unwrap();
        let span = request(&recording, "files.upload", "container-1");
        let get = |name| span.get(name);
        assert_eq!(get("files.media_type").as_deref(), Some("text/plain"));
        assert_eq!(get("files.purpose").as_deref(), Some("assistants"));
        assert_eq!(get("files.id").as_deref(), Some("file-abc"));
        assert_eq!(get("file.size").as_deref(), Some("3"));
        assert_eq!(get("file.name").is_some(), is_sensitive);
    }
}

#[tokio::test]
async fn download_async_traces_expected_data() {
    let (recording, telemetry) = record(false);
    let client = files(Fake::new([Ok(info("file-xyz"))]));
    let options = options(&telemetry, "container-2");
    client.download("file-xyz", options).await.unwrap();
    let span = request(&recording, "files.download", "container-2");
    assert_eq!(span.get("files.id").as_deref(), Some("file-xyz"));
}

#[tokio::test]
async fn get_file_info_async_traces_expected_data() {
    for is_sensitive in [false, true] {
        let (recording, telemetry) = record(is_sensitive);
        let client = files(Fake::new([Ok(info("file-info"))]));
        let options = options(&telemetry, "container-3");
        client.find("file-info", options).await.unwrap();
        let span = request(&recording, "files.get_info", "container-3");
        assert_eq!(span.get("files.id").as_deref(), Some("file-info"));
        assert_eq!(span.get("file.size").as_deref(), Some("2048"));
        let name = is_sensitive.then_some("report.pdf");
        assert_eq!(span.get("file.name").as_deref(), name);
    }
}

/// Nothing starts before the first read. A reader that leaves early gets the count so far.
#[tokio::test]
async fn list_files_async_traces_expected_data() {
    for (read, count) in [(10, "3"), (2, "2")] {
        let (recording, telemetry) = record(false);
        let client = files(Fake::new(
            ["file-1", "file-2", "file-3"].map(|id| Ok(info(id))),
        ));
        let list = client.list(options(&telemetry, "container-4"));
        assert_eq!(recording.names().len(), 0);
        let found: Vec<_> = list.take(read).collect().await;
        assert_eq!(found.len().to_string(), count);
        let span = request(&recording, "files.list", "container-4");
        assert_eq!(span.get("files.list.count").as_deref(), Some(count));
        assert_eq!(span.get("files.purpose").as_deref(), Some("assistants"));
    }
}

#[tokio::test]
async fn delete_async_traces_expected_data() {
    let (recording, telemetry) = record(false);
    let client = files(Fake::new([Ok(info("file-del"))]));
    let options = options(&telemetry, "container-5");
    client.delete("file-del", options).await.unwrap();
    let span = request(&recording, "files.delete", "container-5");
    assert_eq!(span.get("files.id").as_deref(), Some("file-del"));
}

/// The span has the text of the error only with private data.
fn failed(recording: &Recording, name: &str, text: &str) -> SpanRecord {
    let span = recording.span(name);
    assert!(span.is_error());
    assert_eq!(span.get(names::ERROR_TYPE).as_deref(), Some("ChatClient"));
    let status = span.get("otel.status_description").unwrap();
    assert!(status.contains(text));
    let measured = recording.measured(&FILES_DURATION);
    assert_eq!(measured[0].get(names::ERROR_TYPE), Some("ChatClient"));
    span
}

#[tokio::test]
async fn upload_async_on_error_sets_error_status() {
    let (recording, telemetry) = record(true);
    let client = files(Fake::new([Err(broken("upload failed"))]));
    let options = options(&telemetry, "");
    client.upload(file(), options).await.unwrap_err();
    failed(&recording, "files.upload", "upload failed");
}

#[tokio::test]
async fn list_files_async_on_iteration_error_sets_error_status() {
    let (recording, telemetry) = record(true);
    let answers = [Ok(info("file-1")), Err(broken("iteration failed"))];
    let client = files(Fake::new(answers));
    let list = client.list(options(&telemetry, ""));
    let found: Vec<_> = list.collect().await;
    assert!(matches!(found.as_slice(), [Ok(_), Err(_)]));
    let span = failed(&recording, "files.list", "iteration failed");
    assert_eq!(span.get("files.list.count").as_deref(), Some("1"));
}

#[tokio::test]
async fn no_listeners_no_activity_created() {
    let recording = Recorder::start();
    let telemetry = recording.telemetry(&[("ENABLE_INSTRUMENTATION", "false")]);
    let options = options(&telemetry.unwrap(), "");
    let client = files(Fake::new([Ok(info("file-1"))]));
    client.upload(file(), options).await.unwrap();
    assert_eq!(recording.names().len(), 0);
    assert_eq!(recording.measured(&FILES_DURATION).len(), 0);
}

#[tokio::test]
async fn download_async_on_error_sets_error_status() {
    let (recording, telemetry) = record(true);
    let client = files(Fake::new([Err(broken("download failed"))]));
    let options = options(&telemetry, "");
    client.download("file-1", options).await.unwrap_err();
    failed(&recording, "files.download", "download failed");
}

#[tokio::test]
async fn delete_async_on_error_sets_error_status() {
    let (recording, telemetry) = record(true);
    let client = files(Fake::new([Err(broken("delete failed"))]));
    let options = options(&telemetry, "");
    client.delete("file-1", options).await.unwrap_err();
    failed(&recording, "files.delete", "delete failed");
}

#[tokio::test]
async fn get_file_info_async_on_error_sets_error_status() {
    let (recording, telemetry) = record(true);
    let client = files(Fake::new([Err(broken("get info failed"))]));
    let options = options(&telemetry, "");
    client.find("file-1", options).await.unwrap_err();
    failed(&recording, "files.get_info", "get info failed");
}

#[tokio::test]
async fn no_metadata_server_tags_absent() {
    let (recording, telemetry) = record(false);
    let client = files(Fake::at(ServiceInfo::default(), [Ok(info("file-1"))]));
    let options = options(&telemetry, "");
    client.upload(file(), options).await.unwrap();
    let span = recording.span("files.upload");
    for name in [
        "files.provider.name",
        names::SERVER_ADDRESS,
        names::SERVER_PORT,
    ] {
        assert_eq!(span.get(name), None);
    }
}

async fn upload_with_more(is_sensitive: bool) -> SpanRecord {
    let (recording, telemetry) = record(is_sensitive);
    let client = files(Fake::new([Ok(info("file-1"))]));
    let mut options = options(&telemetry, "");
    let extra = json!({"custom.tag1": "value1", "custom.tag2": 42});
    options.extra = extra.as_object().unwrap().clone();
    client.upload(file(), options).await.unwrap();
    recording.span("files.upload")
}

/// They are one attribute with JSON.
#[tokio::test]
async fn additional_properties_tagged_when_sensitive_data_enabled() {
    let span = upload_with_more(true).await;
    let extra = span.json("agent_framework.request.additional_properties");
    let expected = json!({"custom.tag1": "value1", "custom.tag2": 42});
    assert_eq!(extra, Some(expected));
}

#[tokio::test]
async fn additional_properties_not_tagged_when_sensitive_data_disabled() {
    let span = upload_with_more(false).await;
    let extra = span.get("agent_framework.request.additional_properties");
    assert_eq!(extra, None);
}
