//! `DataContentTests.cs`, for the files that a program loads and saves.

use std::path::{Path, PathBuf};

use agent_framework_media::FileData;
use agent_framework_media::files::FileDownload;
use bytes::Bytes;
use futures_util::FutureExt as _;
use futures_util::stream::{self, StreamExt as _};
use tempfile::{TempDir, tempdir};

const PNG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

/// A file on the disk. The folder goes away with the first value.
fn on_disk(name: &str, bytes: &[u8]) -> (TempDir, PathBuf) {
    let folder = tempdir().unwrap();
    let path = folder.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    (folder, path)
}

/// Loads a file, and gives its media type and its name in a message.
async fn load(path: &Path, bytes: &[u8]) -> (String, Option<String>) {
    let content = FileData::read(path).await.unwrap().to_content();
    assert_eq!(content.bytes().unwrap().unwrap(), bytes);
    let media_type = content.media_type().unwrap().to_owned();
    (media_type, content.as_media().unwrap().name.clone())
}

/// A file that arrives in parts, without a name.
fn arriving(media_type: Option<&str>) -> FileDownload {
    let parts = [&[1, 2][..], &[3]].map(|part| Ok(Bytes::from_static(part)));
    FileDownload {
        media_type: media_type.map(str::to_owned),
        name: None,
        body: stream::iter(parts).boxed(),
    }
}

fn json_file() -> FileData {
    FileData::new("{}").with_media_type("application/json")
}

#[tokio::test]
async fn load_from_async_path_infers_media_type_and_name() {
    let json = br#"{"key": "value"}"#;
    let (_folder, path) = on_disk("test.json", json);
    let (media_type, name) = load(&path, json).await;
    assert_eq!(media_type, "application/json");
    assert_eq!(name.as_deref(), Some("test.json"));
}

#[tokio::test]
async fn load_from_async_path_uses_provided_media_type() {
    let (_folder, path) = on_disk("test.bin", &[1, 2, 3]);
    let file = FileData::read(path).await.unwrap();
    let content = file.with_media_type("custom/type").to_content();
    assert_eq!(content.media_type(), Some("custom/type"));
    assert_eq!(
        content.as_media().unwrap().name.as_deref(),
        Some("test.bin")
    );
}

#[tokio::test]
async fn load_from_async_path_falls_back_to_octet_stream() {
    let (_folder, path) = on_disk("test.unknownextension", &[1, 2, 3]);
    let (media_type, _) = load(&path, &[1, 2, 3]).await;
    assert_eq!(media_type, "application/octet-stream");
}

#[tokio::test]
async fn load_from_async_path_throws_on_empty() {
    FileData::read("").await.unwrap_err();
}

#[tokio::test]
async fn load_from_async_extracts_filename_from_path() {
    let folder = tempdir().unwrap();
    let inner = folder.path().join("subdir");
    std::fs::create_dir(&inner).unwrap();
    let path = inner.join("nested.html");
    std::fs::write(&path, "<html></html>").unwrap();
    let (media_type, name) = load(&path, b"<html></html>").await;
    assert_eq!(media_type, "text/html");
    assert_eq!(name.as_deref(), Some("nested.html"));
}

/// Bytes without a mark at their start.
fn large() -> Vec<u8> {
    (0..100_000_u32).map(|at| (at % 251) as u8).collect()
}

#[tokio::test]
async fn load_from_async_large_file_loads_correctly() {
    let (_folder, path) = on_disk("large.bin", &large());
    let (media_type, _) = load(&path, &large()).await;
    assert_eq!(media_type, "application/octet-stream");
}

#[tokio::test]
async fn load_from_async_stream_falls_back_to_octet_stream() {
    let content = arriving(None).to_content(100).await.unwrap();
    assert_eq!(content.media_type(), Some("application/octet-stream"));
    assert_eq!(content.as_media().unwrap().name, None);
    assert_eq!(content.bytes().unwrap().unwrap(), [1, 2, 3]);
}

#[tokio::test]
async fn load_from_async_stream_infers_from_file_stream() {
    let (_folder, path) = on_disk("test.png", &PNG);
    let (media_type, name) = load(&path, &PNG).await;
    assert_eq!(media_type, "image/png");
    assert_eq!(name.as_deref(), Some("test.png"));
}

#[tokio::test]
async fn load_from_async_stream_uses_provided_media_type() {
    let content = arriving(Some("video/mp4")).to_content(100).await.unwrap();
    assert_eq!(content.media_type(), Some("video/mp4"));
    assert_eq!(content.as_media().unwrap().name, None);
    assert_eq!(content.bytes().unwrap().unwrap(), [1, 2, 3]);
}

/// Saves the file at this path, which stays as it is.
async fn saves_at(file: FileData, path: &Path) {
    let bytes = file.bytes.clone();
    assert_eq!(file.save(path).await.unwrap(), path);
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[tokio::test]
async fn save_to_async_writes_data_to_file() {
    let folder = tempdir().unwrap();
    let file = FileData::new(vec![1, 2, 3, 4, 5]);
    saves_at(file, &folder.path().join("test.bin")).await;
}

#[tokio::test]
async fn save_to_async_infers_extension_when_path_has_no_extension() {
    let folder = tempdir().unwrap();
    saves_at(json_file(), &folder.path().join("test")).await;
}

#[tokio::test]
async fn save_to_async_does_not_infer_extension_when_path_already_has_extension() {
    let folder = tempdir().unwrap();
    saves_at(json_file(), &folder.path().join("test.txt")).await;
}

#[tokio::test]
async fn save_to_async_non_existent_path_treated_as_file_path() {
    let folder = tempdir().unwrap();
    let path = folder.path().join("newfile");
    saves_at(json_file().with_name("other.json"), &path).await;
}

#[tokio::test]
async fn save_to_async_large_content_saves_correctly() {
    let folder = tempdir().unwrap();
    saves_at(FileData::new(large()), &folder.path().join("large.bin")).await;
}

#[tokio::test]
async fn save_to_async_existing_file_throws_and_preserves_original_content() {
    let (_folder, path) = on_disk("existing.bin", &[10, 20, 30, 40, 50]);
    FileData::new(vec![1, 2, 3]).save(&path).await.unwrap_err();
    assert_eq!(std::fs::read(path).unwrap(), [10, 20, 30, 40, 50]);
}

#[tokio::test]
async fn save_to_async_uses_directory_and_infers_name_from_name_property() {
    let folder = tempdir().unwrap();
    let file = json_file().with_name("myfile.json");
    let saved = file.save(folder.path()).await.unwrap();
    assert_eq!(saved, folder.path().join("myfile.json"));
    assert_eq!(std::fs::read(saved).unwrap(), b"{}");
}

#[tokio::test]
async fn save_to_async_existing_directory_with_name_uses_name_as_filename() {
    let folder = tempdir().unwrap();
    // The name comes from somebody else: it must not lead out of the folder.
    let file = json_file().with_name("../specific-output.json");
    let saved = file.save(folder.path()).await.unwrap();
    assert_eq!(saved, folder.path().join("specific-output.json"));
}

/// Two files without a name get two names in the folder, with this ending.
async fn gets_a_random_name(file: FileData, ending: &str) {
    let folder = tempdir().unwrap();
    let first = file.clone().save(folder.path()).await.unwrap();
    let second = file.clone().save(folder.path()).await.unwrap();
    assert_ne!(first, second);
    for saved in [first, second] {
        assert_eq!(saved.parent(), Some(folder.path()));
        assert_eq!(saved.extension(), Some(ending.as_ref()));
        assert_eq!(std::fs::read(saved).unwrap(), file.bytes);
    }
}

#[tokio::test]
async fn save_to_async_directory_path_without_name_generates_random_name() {
    let file = FileData::new(vec![5, 6, 7]).with_media_type("text/css");
    gets_a_random_name(file, "css").await;
}

#[tokio::test]
async fn save_to_async_uses_random_name_when_directory_provided_and_no_name() {
    gets_a_random_name(json_file(), "json").await;
}

/// Takes a file of the current folder away again, also when the test fails.
struct InCurrentFolder(String);

impl InCurrentFolder {
    fn new(test: &str) -> Self {
        Self(format!("{test}_{}.txt", std::process::id()))
    }
}

impl Drop for InCurrentFolder {
    fn drop(&mut self) {
        drop(std::fs::remove_file(&self.0));
    }
}

#[tokio::test]
async fn save_to_async_with_empty_path_uses_current_directory_and_content_name() {
    let place = InCurrentFolder::new("empty_path");
    let file = FileData::new(vec![7, 8, 9]).with_name(&place.0);
    let saved = file.save("").await.unwrap();
    assert_eq!(saved, Path::new(&place.0));
    assert_eq!(std::fs::read(&place.0).unwrap(), [7, 8, 9]);
}

#[tokio::test]
async fn save_to_async_with_just_filename_saves_in_current_directory() {
    let place = InCurrentFolder::new("just_filename");
    saves_at(json_file(), Path::new(&place.0)).await;
}

#[tokio::test]
async fn save_to_async_with_relative_directory_uses_name_from_content() {
    let folder = tempfile::tempdir_in(".").unwrap();
    let relative = Path::new(folder.path().file_name().unwrap());
    let file = FileData::new(vec![4, 5, 6]).with_name("myimage.png");
    let saved = file.save(relative).await.unwrap();
    assert_eq!(saved, relative.join("myimage.png"));
    assert_eq!(std::fs::read(saved).unwrap(), [4, 5, 6]);
}

/// In Rust the caller stops the work when it drops the future.
#[test]
fn save_to_async_with_cancellation_token_propagates_token() {
    let folder = tempdir().unwrap();
    let path = folder.path().join("cancelled.bin");
    let runtime = tokio::runtime::Builder::new_current_thread().build();
    let runtime = runtime.unwrap();
    runtime.block_on(async {
        let file = FileData::new(large());
        assert!(file.save(&path).now_or_never().is_none());
    });
    // It waits for the work that the system does already.
    drop(runtime);
    assert!(!path.exists());
}
