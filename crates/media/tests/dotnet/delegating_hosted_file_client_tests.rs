use std::sync::Arc;

use agent_framework_media::files::{FileClient, FileOptions};
use agent_framework_media::{FileData, Layers};
use futures_util::TryStreamExt;

use crate::support::{FakeFiles, FileCall};

/// A client with a layer that changes nothing.
fn clients() -> (FakeFiles, Arc<dyn FileClient>) {
    let inner = FakeFiles::with_file(FileData::new(vec![1, 2, 3]));
    let client = Layers::<dyn FileClient>::new(inner.clone())
        .configure(|_| {})
        .build();
    (inner, client)
}

fn options() -> FileOptions {
    FileOptions::in_scope("scope")
}

fn check(call: &FileCall, work: &str, id: &str) {
    assert_eq!((call.work, call.id.as_str()), (work, id));
    assert_eq!(call.options.scope.as_deref(), Some("scope"));
}

#[tokio::test]
async fn upload_async_defaults_to_inner_client_async() {
    let (inner, client) = clients();
    let file = FileData::new(vec![7]).with_name("a.txt");
    let info = client.upload(file.clone(), options()).await.unwrap();
    assert_eq!(info.id, "file-1");
    let call = inner.call();
    check(&call, "upload", "");
    assert_eq!(call.file, file);
}

#[tokio::test]
async fn download_async_defaults_to_inner_client_async() {
    let (inner, client) = clients();
    let file = client.download("id", options()).await.unwrap();
    assert_eq!(file.read(3).await.unwrap().bytes[..], [1, 2, 3]);
    check(&inner.call(), "download", "id");
}

#[tokio::test]
async fn get_file_info_async_defaults_to_inner_client_async() {
    let (inner, client) = clients();
    let info = client.find("id", options()).await.unwrap().unwrap();
    assert_eq!(info.id, "id");
    check(&inner.call(), "find", "id");
}

#[tokio::test]
async fn list_files_async_defaults_to_inner_client_async() {
    let (inner, client) = clients();
    let files: Vec<_> = client.list(options()).try_collect().await.unwrap();
    assert_eq!(files.len(), 2);
    check(&inner.call(), "list", "");
}

#[tokio::test]
async fn delete_async_defaults_to_inner_client_async() {
    let (inner, client) = clients();
    assert!(client.delete("id", options()).await.unwrap());
    check(&inner.call(), "delete", "id");
}
