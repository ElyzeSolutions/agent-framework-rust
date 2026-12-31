use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_media::files::{FileClient, FileOptions};
use agent_framework_media::{FileData, Layers};
use agent_framework_testkit::Logs;
use futures_util::StreamExt;

use crate::support::{FakeFiles, split};

const PRIVATE: &str = "private words";

/// Does one work with a client and returns its log without the lines with content.
async fn log(work: &str, error: Option<ErrorKind>) -> Vec<String> {
    let logs = Logs::start();
    let inner = FakeFiles {
        error: error.map(|kind| Error::new(kind, PRIVATE)),
        ..FakeFiles::default()
    };
    let client = Layers::<dyn FileClient>::new(inner).logged().build();
    let options = FileOptions::for_purpose(PRIVATE);
    let failed = match work {
        "upload" => {
            let file = FileData::new(vec![1]).with_name(PRIVATE);
            client.upload(file, options).await.is_err()
        }
        "download" => client.download("id", options).await.is_err(),
        "find" => client.find("id", options).await.is_err(),
        "delete" => client.delete("id", options).await.is_err(),
        _ => {
            let files: Vec<_> = client.list(options).collect().await;
            files.iter().any(Result::is_err)
        }
    };
    assert_eq!(failed, error.is_some());
    let (with_content, without) = split(logs.lines());
    assert!(with_content.iter().any(|line| line.contains(PRIVATE)));
    assert!(
        !without.iter().any(|line| line.contains(PRIVATE)),
        "{without:?}"
    );
    assert!(without[0].contains("The file request starts.") && without[0].contains(work));
    without
}

async fn succeeds(work: &str) {
    let lines = log(work, None).await;
    assert!(lines[1].contains("The file request is done."), "{lines:?}");
}

async fn fails(work: &str, kind: ErrorKind) {
    let lines = log(work, Some(kind)).await;
    assert!(lines[1].contains("The file request failed."), "{lines:?}");
    assert!(lines[1].contains(&format!("{kind:?}")), "{lines:?}");
}

#[tokio::test]
async fn upload_async_logs_invocation_and_completion() {
    succeeds("upload").await;
}

#[tokio::test]
async fn download_async_logs_invocation_and_completion() {
    succeeds("download").await;
}

#[tokio::test]
async fn get_file_info_async_logs_invocation_and_completion() {
    succeeds("find").await;
}

#[tokio::test]
async fn delete_async_logs_invocation_and_completion() {
    succeeds("delete").await;
}

#[tokio::test]
async fn list_files_async_logs_invocation_and_completion() {
    succeeds("list").await;
}

#[tokio::test]
async fn upload_async_on_exception_logs_error() {
    fails("upload", ErrorKind::Other).await;
}

#[tokio::test]
async fn upload_async_on_cancellation_logs_canceled() {
    fails("upload", ErrorKind::Cancelled).await;
}

#[tokio::test]
async fn download_async_on_exception_logs_error() {
    fails("download", ErrorKind::Other).await;
}

#[tokio::test]
async fn get_file_info_async_on_exception_logs_error() {
    fails("find", ErrorKind::Other).await;
}

#[tokio::test]
async fn delete_async_on_exception_logs_error() {
    fails("delete", ErrorKind::Other).await;
}

#[tokio::test]
async fn delete_async_on_cancellation_logs_canceled() {
    fails("delete", ErrorKind::Cancelled).await;
}

#[tokio::test]
async fn list_files_async_on_iteration_exception_logs_error() {
    fails("list", ErrorKind::Other).await;
}
