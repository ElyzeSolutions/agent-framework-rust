use std::path::Path;

use agent_framework_core::types::{Content, ErrorKind};
use agent_framework_media::FileData;
use agent_framework_media::files::{FileClient as _, FileClientExt as _, FileInfo, FileOptions};
use tempfile::tempdir;

use crate::support::FakeFiles;

fn options() -> FileOptions {
    FileOptions::default()
}

fn named(bytes: &'static [u8], name: &str) -> FakeFiles {
    FakeFiles::with_file(FileData::new(bytes).with_name(name))
}

#[tokio::test]
async fn upload_async_data_content_passes_correct_args() {
    let mut content = Content::data([10, 20, 30], "application/pdf");
    content.as_media_mut().unwrap().name = Some("doc.pdf".to_owned());
    let client = FakeFiles::default();
    let file = FileData::from_content(&content).unwrap();
    let info = client.upload(file, options()).await.unwrap();

    let file = client.call().file;
    assert_eq!(file.bytes[..], [10, 20, 30]);
    assert_eq!(file.media_type.as_deref(), Some("application/pdf"));
    assert_eq!(file.name.as_deref(), Some("doc.pdf"));
    assert_eq!(info.id, "file-1");
}

#[tokio::test]
async fn upload_async_file_path_creates_stream_and_infers_media_type() {
    let folder = tempdir().unwrap();
    let path = folder.path().join("test.txt");
    std::fs::write(&path, "ABC").unwrap();
    let client = FakeFiles::default();
    client.upload_path(&path, options()).await.unwrap();

    let file = client.call().file;
    assert_eq!(file.bytes[..], *b"ABC");
    assert_eq!(file.media_type.as_deref(), Some("text/plain"));
    assert_eq!(file.name.as_deref(), Some("test.txt"));
}

#[tokio::test]
async fn upload_async_file_path_empty_path_throws() {
    let client = FakeFiles::default();
    client
        .upload_path(Path::new(""), options())
        .await
        .unwrap_err();
    assert!(client.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn download_to_async_saves_stream_to_file_path() {
    let folder = tempdir().unwrap();
    let path = folder.path().join("download.bin");
    let client = FakeFiles::with_file(FileData::new(vec![1, 2, 3, 4, 5]));
    let saved = client.download_to("file-dl", &path, options()).await;
    assert_eq!(saved.unwrap(), path);
    assert_eq!(client.call().id, "file-dl");
    assert_eq!(std::fs::read(path).unwrap(), [1, 2, 3, 4, 5]);
}

#[tokio::test]
async fn download_to_async_directory_path_uses_file_name() {
    let folder = tempdir().unwrap();
    let client = named(&[10, 20], "result.bin");
    let saved = client
        .download_to("file-dl2", folder.path(), options())
        .await;
    let saved = saved.unwrap();
    assert_eq!(saved, folder.path().join("result.bin"));
    assert_eq!(std::fs::read(saved).unwrap(), [10, 20]);
}

#[tokio::test]
async fn download_to_async_directory_path_no_file_name_uses_file_id() {
    for (media_type, ending) in [
        (None, ""),
        (Some(""), ""),
        (Some("application/unknown"), ""),
        (Some("text/plain"), ".txt"),
        (Some("text/plain; charset=utf-8"), ".txt"),
        (Some("TEXT/PLAIN"), ".txt"),
    ] {
        let folder = tempdir().unwrap();
        let mut file = FileData::new(vec![99]);
        file.media_type = media_type.map(str::to_owned);
        let client = FakeFiles::with_file(file);
        let saved = client.download_to("file-id-fallback", folder.path(), options());
        let saved = saved.await.unwrap();
        let name = format!("file-id-fallback{ending}");
        assert_eq!(saved, folder.path().join(name));
        assert_eq!(std::fs::read(saved).unwrap(), [99]);
    }
}

#[tokio::test]
async fn download_to_async_empty_destination_path_uses_current_directory() {
    let name = format!("output_{}.bin", std::process::id());
    let client = named(&[42, 43], &name);
    let saved = client
        .download_to("file-cwd", Path::new(""), options())
        .await;
    let bytes = std::fs::read(&name);
    std::fs::remove_file(&name).unwrap();
    assert_eq!(saved.unwrap(), Path::new(&name));
    assert_eq!(bytes.unwrap(), [42, 43]);
}

#[tokio::test]
async fn download_to_async_file_already_exists_throws() {
    let folder = tempdir().unwrap();
    let path = folder.path().join("existing.bin");
    std::fs::write(&path, [1, 2, 3]).unwrap();
    let client = FakeFiles::with_file(FileData::new(vec![4, 5, 6]));
    let error = client.download_to("file-dup", &path, options()).await;
    error.unwrap_err();
    assert_eq!(std::fs::read(path).unwrap(), [1, 2, 3]);
}

async fn refuses_id_for_data(id: &str) {
    let client = FakeFiles::default();
    let error = client.download_data(id, 100, options()).await;
    assert_eq!(error.unwrap_err().kind(), ErrorKind::InvalidValue);
    assert!(client.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn download_as_data_content_async_empty_file_id_throws() {
    refuses_id_for_data("").await;
}

#[tokio::test]
async fn download_as_data_content_async_whitespace_file_id_throws() {
    refuses_id_for_data("   ").await;
}

async fn refuses_id(id: &str) {
    let client = FakeFiles::default();
    let folder = tempdir().unwrap();
    let error = client.download_to(id, folder.path(), options()).await;
    assert_eq!(error.unwrap_err().kind(), ErrorKind::InvalidValue);
    let content = Content::hosted_file(id);
    let error = client.download_content(&content, options());
    assert_eq!(error.await.unwrap_err().kind(), ErrorKind::InvalidValue);
    assert!(client.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn download_to_async_empty_file_id_throws() {
    refuses_id("").await;
}

#[tokio::test]
async fn download_to_async_whitespace_file_id_throws() {
    refuses_id("   ").await;
}

#[tokio::test]
async fn download_async_hosted_file_content_passes_file_id() {
    let client = FakeFiles::default();
    let content = Content::hosted_file("file-hfc");
    client.download_content(&content, options()).await.unwrap();
    assert_eq!(client.call().id, "file-hfc");
}

fn scoped(scope: &str) -> Content {
    let mut info = FileInfo::new("file-scoped");
    info.scope = Some(scope.to_owned());
    info.to_content()
}

#[tokio::test]
async fn download_async_hosted_file_content_flows_scope() {
    let client = FakeFiles::default();
    let content = scoped("container-42");
    client.download_content(&content, options()).await.unwrap();
    let scope = client.call().options.scope;
    assert_eq!(scope.as_deref(), Some("container-42"));
}

#[tokio::test]
async fn download_async_hosted_file_content_explicit_options_scope_wins() {
    let client = FakeFiles::default();
    let content = scoped("container-from-content");
    let options = FileOptions::in_scope("container-from-options");
    client.download_content(&content, options).await.unwrap();
    let scope = client.call().options.scope;
    assert_eq!(scope.as_deref(), Some("container-from-options"));
}

#[tokio::test]
async fn download_as_data_content_async_returns_correct_data_content() {
    let client = named(&[7, 8, 9], "photo.png");
    let file = client.download_data("file-dc", 100, options()).await;
    let content = file.unwrap().to_content();
    assert_eq!(client.call().id, "file-dc");
    assert_eq!(content.bytes().unwrap().unwrap(), [7, 8, 9]);
    assert_eq!(content.media_type(), Some("image/png"));
    let name = content.as_media().unwrap().name.as_deref();
    assert_eq!(name, Some("photo.png"));
}
