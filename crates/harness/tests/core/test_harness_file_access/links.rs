//! Links in the folder of a store. None of them can lead out of it, or to another place in it.

use std::fs;
use std::path::Path;

use agent_framework_harness::files::{DiskFileStore, FileQuery, FileStore, WriteMode};

use super::disk;
use crate::stores::{directories, files, found, refused, text, write};

/// The words of the error for a link.
const LINK: &str = "symbolic link";

/// Makes a link. Without the right for it the answer is `false`, and the test proves nothing.
fn link(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::fs::{symlink_dir, symlink_file};

        let make = if target.is_dir() {
            symlink_dir(target, link)
        } else {
            symlink_file(target, link)
        };
        if make.is_err() {
            return false;
        }
    }
    true
}

/// A junction needs no right.
#[cfg(windows)]
fn junction(target: &Path, link: &Path) {
    let mut command = std::process::Command::new("cmd");
    let made = command.args(["/C", "mklink", "/J"]).arg(link).arg(target);
    assert!(made.output().unwrap().status.success());
}

#[cfg(not(windows))]
fn junction(_: &Path, _: &Path) {
    panic!("Only Windows has junctions.");
}

#[tokio::test]
async fn test_filesystem_store_rejects_symlinks_into_root() {
    let folder = tempfile::tempdir().unwrap();
    let outside = folder.path().join("outside.txt");
    fs::write(&outside, "outside").unwrap();
    let root = folder.path().join("root");
    fs::create_dir(&root).unwrap();
    if !link(&outside, &root.join("link.txt")) {
        return;
    }
    let store = DiskFileStore::new(&root).unwrap();
    refused(store.read("link.txt").await, LINK);
    let written = store.write("link.txt", "stomp", WriteMode::Replace).await;
    refused(written, LINK);
    assert_eq!(fs::read_to_string(&outside).unwrap(), "outside");
    assert_eq!(files(&store, "").await.len(), 0);
}

/// Python gives the search a name that became a link after the walk. Here a store does the same with a real link.
#[tokio::test]
async fn test_filesystem_search_does_not_read_through_a_symlink() {
    use agent_framework_core::BoxFuture;
    use agent_framework_harness::files::{FileEntry, FileError};

    /// The walk still sees a file.
    struct Late(DiskFileStore);

    impl FileStore for Late {
        fn write<'a>(
            &'a self,
            path: &'a str,
            text: &'a str,
            mode: WriteMode,
        ) -> BoxFuture<'a, Result<(), FileError>> {
            self.0.write(path, text, mode)
        }

        fn read<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<Option<String>, FileError>> {
            self.0.read(path)
        }

        fn delete<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<bool, FileError>> {
            self.0.delete(path)
        }

        fn list<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Vec<FileEntry>, FileError>> {
            Box::pin(async { Ok(vec![FileEntry::file("notes.txt")]) })
        }

        fn has_file<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<bool, FileError>> {
            self.0.has_file(path)
        }

        fn create_directory<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<(), FileError>> {
            self.0.create_directory(path)
        }
    }

    let folder = tempfile::tempdir().unwrap();
    let outside = folder.path().join("outside.txt");
    fs::write(&outside, "needle\n").unwrap();
    let root = folder.path().join("root");
    fs::create_dir(&root).unwrap();
    let notes = root.join("notes.txt");
    let store = Late(DiskFileStore::new(&root).unwrap());
    let query = FileQuery::new("", "needle").recursive();
    fs::write(&notes, "needle\n").unwrap();
    assert_eq!(found(&store, query.clone()).await, ["notes.txt"]);

    fs::remove_file(&notes).unwrap();
    if link(&outside, &notes) {
        assert_eq!(found(&store, query).await.len(), 0);
    }
}

#[tokio::test]
async fn test_filesystem_store_rejects_in_root_symlinks() {
    let (folder, store) = disk();
    let real = folder.path().join("real.txt");
    fs::write(&real, "payload").unwrap();
    if !link(&real, &folder.path().join("alias.txt")) {
        return;
    }
    refused(store.read("alias.txt").await, LINK);
    assert_eq!(text(&store, "real.txt").await, "payload");
}

#[tokio::test]
async fn test_filesystem_store_search_and_list_skip_symlinked_directories() {
    let folder = tempfile::tempdir().unwrap();
    let outside = folder.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("secret.md"), "ERROR outside the root").unwrap();
    let root = folder.path().join("root");
    let store = DiskFileStore::new(&root).unwrap();
    write(&store, "inside.md", "ERROR inside").await;
    if !link(&outside, &root.join("linked")) {
        return;
    }
    assert_eq!(directories(&store, "").await.len(), 0);
    let query = FileQuery::new("", "error").recursive();
    assert_eq!(found(&store, query).await, ["inside.md"]);
}

#[tokio::test]
#[cfg_attr(not(windows), ignore = "only Windows has junctions")]
async fn test_filesystem_store_search_and_list_skip_junctioned_directories() {
    let folder = tempfile::tempdir().unwrap();
    let outside = folder.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("secret.md"), "ERROR outside the root").unwrap();
    let root = folder.path().join("root");
    let store = DiskFileStore::new(&root).unwrap();
    write(&store, "inside.md", "ERROR inside").await;
    junction(&outside, &root.join("linked"));
    refused(store.read("linked/secret.md").await, LINK);
    assert_eq!(directories(&store, "").await.len(), 0);
    let query = FileQuery::new("", "error").recursive();
    assert_eq!(found(&store, query).await, ["inside.md"]);
    fs::remove_dir(root.join("linked")).unwrap();
}

#[tokio::test]
async fn test_filesystem_store_rejects_a_root_that_is_a_link_before_first_use() {
    let folder = tempfile::tempdir().unwrap();
    let outside = folder.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("secret.txt"), "needle\n").unwrap();
    let root = folder.path().join("root");
    // The root is made with the first file. Until then somebody can put a link there.
    let store = DiskFileStore::new(&root).unwrap();
    if !link(&outside, &root) {
        return;
    }
    refused(store.search(&FileQuery::new("", "needle")).await, LINK);
    refused(store.list("").await, LINK);
}

#[tokio::test]
#[cfg_attr(not(windows), ignore = "only Windows has junctions")]
async fn test_filesystem_store_rejects_a_root_replaced_by_a_junction() {
    let folder = tempfile::tempdir().unwrap();
    let outside = folder.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("secret.txt"), "needle\n").unwrap();
    let root = folder.path().join("root");
    fs::create_dir(&root).unwrap();
    let store = DiskFileStore::new(&root).unwrap();
    let query = FileQuery::new("", "needle");
    assert_eq!(found(&store, query.clone()).await.len(), 0);
    fs::remove_dir(&root).unwrap();
    junction(&outside, &root);
    refused(store.search(&query).await, LINK);
    refused(store.list("").await, LINK);
    fs::remove_dir(&root).unwrap();
}

/// Python fails the look at the folder. Here the folder before it does not let us look.
#[cfg(unix)]
#[tokio::test]
async fn test_filesystem_store_symlink_probe_fails_closed_on_oserror() {
    use std::os::unix::fs::PermissionsExt;

    let (folder, store) = disk();
    write(&store, "same/same/ok.txt", "content").await;
    let closed = folder.path().join("same");
    let set = |rights| fs::set_permissions(&closed, fs::Permissions::from_mode(rights)).unwrap();
    set(0o444);
    // The administrator can look into each folder.
    let is_closed = fs::symlink_metadata(closed.join("same")).is_err();
    let read = store.read("same/same/ok.txt").await;
    set(0o755);
    if is_closed {
        refused(read, "'same/same'");
    }
}

#[tokio::test]
async fn test_filesystem_store_rejects_symlink_on_delete_search_and_list() {
    let folder = tempfile::tempdir().unwrap();
    let outside = folder.path().join("outside.txt");
    fs::write(&outside, "outside").unwrap();
    let outside_folder = folder.path().join("outside_dir");
    fs::create_dir(&outside_folder).unwrap();
    let root = folder.path().join("root");
    fs::create_dir(&root).unwrap();
    let is_linked = link(&outside, &root.join("link.txt"));
    if !is_linked || !link(&outside_folder, &root.join("alias_dir")) {
        return;
    }
    let store = DiskFileStore::new(&root).unwrap();
    refused(store.delete("link.txt").await, LINK);
    assert!(outside.exists());
    let query = FileQuery::new("alias_dir", "anything");
    refused(store.search(&query).await, LINK);
    refused(store.list("alias_dir").await, LINK);
}

#[tokio::test]
async fn test_filesystem_store_rejects_symlinked_intermediate_directory() {
    let folder = tempfile::tempdir().unwrap();
    let outside = folder.path().join("outside_dir");
    fs::create_dir(&outside).unwrap();
    let secret = outside.join("secret.txt");
    fs::write(&secret, "payload").unwrap();
    let root = folder.path().join("root");
    fs::create_dir(&root).unwrap();
    if !link(&outside, &root.join("aliased_dir")) {
        return;
    }
    let store = DiskFileStore::new(&root).unwrap();
    let path = "aliased_dir/secret.txt";
    refused(store.read(path).await, LINK);
    refused(store.write(path, "stomp", WriteMode::Replace).await, LINK);
    refused(store.delete(path).await, LINK);
    assert_eq!(fs::read_to_string(&secret).unwrap(), "payload");
}
