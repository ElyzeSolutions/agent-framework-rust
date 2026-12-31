use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_media::files::{
    FileClient, FileClientExt as _, FileDownload, FileInfo, FileList, FileOptions,
};
use agent_framework_media::{FileData, ServiceInfo};
use agent_framework_testkit::in_time;
use bytes::Bytes;
use futures_util::FutureExt;
use futures_util::stream::{self, StreamExt};
use tempfile::tempdir;

/// Has one file, and a way in which its download ends.
struct OneFile {
    info: ServiceInfo,
    name: &'static str,
    end: End,
}

#[derive(Clone, Copy)]
enum End {
    Good,
    Broken,
    Silent,
}

fn client(name: &'static str, end: End) -> OneFile {
    OneFile {
        info: ServiceInfo::default(),
        name,
        end,
    }
}

impl FileClient for OneFile {
    fn info(&self) -> &ServiceInfo {
        &self.info
    }

    fn upload(&self, _: FileData, _: FileOptions) -> BoxFuture<'_, Result<FileInfo>> {
        unreachable!("no test uploads")
    }

    fn download<'a>(&'a self, _: &'a str, _: FileOptions) -> BoxFuture<'a, Result<FileDownload>> {
        let start = stream::iter([Ok(Bytes::from_static(b"start"))]);
        let body = match self.end {
            End::Good => start.boxed(),
            End::Broken => {
                let error = Err(Error::new(ErrorKind::Other, "broken"));
                start.chain(stream::iter([error])).boxed()
            }
            End::Silent => start.chain(stream::pending()).boxed(),
        };
        let file = FileDownload {
            media_type: None,
            name: Some(self.name.to_owned()),
            body,
        };
        Box::pin(std::future::ready(Ok(file)))
    }

    fn find<'a>(&'a self, _: &'a str, _: FileOptions) -> BoxFuture<'a, Result<Option<FileInfo>>> {
        unreachable!("no test looks for a file")
    }

    fn list(&self, _: FileOptions) -> FileList {
        unreachable!("no test lists files")
    }

    fn delete<'a>(&'a self, _: &'a str, _: FileOptions) -> BoxFuture<'a, Result<bool>> {
        unreachable!("no test deletes")
    }
}

#[tokio::test]
async fn a_name_of_the_provider_stays_in_the_folder() {
    let folder = tempdir().unwrap();
    let inner = folder.path().join("inner");
    std::fs::create_dir(&inner).unwrap();
    for (name, wanted) in [
        ("../../outside.txt", "outside.txt"),
        ("/etc/passwd", "passwd"),
        ("..", "file-1"),
    ] {
        let client = client(name, End::Good);
        let saved = client.download_to("file-1", &inner, FileOptions::default());
        assert_eq!(saved.await.unwrap(), inner.join(wanted));
    }
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
}

#[tokio::test]
async fn an_id_is_no_path() {
    let folder = tempdir().unwrap();
    let client = client("", End::Good);
    let saved = client.download_to("../evil", folder.path(), FileOptions::default());
    assert_eq!(saved.await.unwrap(), folder.path().join(".._evil"));
}

#[tokio::test]
async fn a_broken_or_dropped_download_leaves_no_file() {
    let folder = tempdir().unwrap();
    let broken = client("a.txt", End::Broken);
    let saved = broken.download_to("id", folder.path(), FileOptions::default());
    saved.await.unwrap_err();
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);

    let silent = client("a.txt", End::Silent);
    let mut saved = silent.download_to("id", folder.path(), FileOptions::default());
    let path = folder.path().join("a.txt");
    while !path.exists() {
        assert!((&mut saved).now_or_never().is_none());
        tokio::task::yield_now().await;
    }
    drop(saved);
    // The system can still be busy with the new file.
    let is_gone = async {
        while path.exists() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    in_time(is_gone).await;
}

#[tokio::test]
async fn a_file_that_is_too_long_is_an_error() {
    let client = client("a.txt", End::Silent);
    let file = client.download("id", FileOptions::default()).await.unwrap();
    let error = file.read(4).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}
