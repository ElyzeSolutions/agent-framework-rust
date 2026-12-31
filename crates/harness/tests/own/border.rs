//! Nothing leaves the folder of a store, also when somebody changes the folders at the same time.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use agent_framework_harness::files::{DiskFileStore, FileError, FileQuery, FileStore, WriteMode};
use agent_framework_testkit::symlink;

fn is_refused<T>(result: &Result<T, FileError>) -> bool {
    matches!(result, Err(FileError::Refused(_)))
}

/// Changes a folder to a link and back, as fast as it can.
fn swap(root: &Path, outside: &Path, stop: &AtomicBool) -> u32 {
    let (door, real) = (root.join("door"), root.join("real"));
    let mut count = 0;
    while !stop.load(Ordering::Relaxed) {
        if fs::rename(&door, &real).is_ok() && symlink(outside, &door).is_ok() {
            count += 1;
        }
        // The store can make the folder again while it is away.
        if fs::remove_file(&door).is_err() && fs::remove_dir(&door).is_err() {
            let _ = fs::remove_dir_all(&door);
        }
        let _ = fs::rename(&real, &door);
    }
    count
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_link_that_comes_between_two_steps_leads_nowhere() {
    let folder = tempfile::tempdir().unwrap();
    let (root, outside) = (folder.path().join("root"), folder.path().join("outside"));
    fs::create_dir_all(root.join("door")).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("secret.txt"), "SECRET").unwrap();
    let store = DiskFileStore::new(&root).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let (stopped, target) = (Arc::clone(&stop), outside.clone());
    let swaps = std::thread::spawn(move || swap(&root, &target, &stopped));

    let end = Instant::now() + Duration::from_secs(2);
    let query = FileQuery::new("", "SECRET").recursive();
    while Instant::now() < end {
        // Each call can fail here. It must only not reach the other folder.
        if let Ok(text) = store.read("door/secret.txt").await {
            assert_eq!(text, None);
        }
        let _ = store.write("door/new.txt", "x", WriteMode::Replace).await;
        let _ = store.create_directory("door/below").await;
        assert!(!matches!(store.delete("door/secret.txt").await, Ok(true)));
        if let Ok(results) = store.search(&query).await {
            assert_eq!(results, []);
        }
        if let Ok(entries) = store.list("door").await {
            assert!(entries.iter().all(|entry| entry.name != "secret.txt"));
        }
    }
    stop.store(true, Ordering::Relaxed);
    assert!(swaps.join().unwrap() > 0);
    let names = fs::read_dir(&outside).unwrap();
    let names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(names, ["secret.txt"]);
    let text = fs::read_to_string(outside.join("secret.txt")).unwrap();
    assert_eq!(text, "SECRET");
}

#[tokio::test]
async fn a_link_without_a_target_is_refused_too() {
    let folder = tempfile::tempdir().unwrap();
    let (root, target) = (folder.path().join("root"), folder.path().join("new.txt"));
    fs::create_dir(&root).unwrap();
    symlink(&target, root.join("link.txt")).unwrap();
    let store = DiskFileStore::new(&root).unwrap();
    for mode in [WriteMode::Replace, WriteMode::CreateNew] {
        assert!(is_refused(&store.write("link.txt", "x", mode).await));
        assert!(is_refused(&store.write("link.txt/x", "x", mode).await));
    }
    assert!(is_refused(&store.create_directory("link.txt").await));
    assert!(is_refused(&store.has_file("link.txt").await));
    assert!(is_refused(&store.delete_directory("link.txt").await));
    assert!(!target.exists());
}

/// A folder before the root becomes a link after the store was made.
#[tokio::test]
async fn a_link_before_the_root_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let (parent, other) = (folder.path().join("parent"), folder.path().join("other"));
    fs::create_dir_all(other.join("root")).unwrap();
    fs::write(other.join("root/secret.txt"), "SECRET").unwrap();
    let store = DiskFileStore::new(parent.join("root")).unwrap();
    symlink(&other, &parent).unwrap();
    assert!(is_refused(&store.read("secret.txt").await));
    assert!(is_refused(&store.list("").await));
    let written = store.write("new.txt", "x", WriteMode::Replace).await;
    assert!(is_refused(&written));
    assert!(!other.join("root/new.txt").exists());
}

/// The program can choose a root behind a link. Only links that come later are a danger.
#[tokio::test]
async fn a_root_that_was_a_link_from_the_start_works() {
    let folder = tempfile::tempdir().unwrap();
    let (real, link) = (folder.path().join("real"), folder.path().join("link"));
    fs::create_dir(&real).unwrap();
    symlink(&real, &link).unwrap();
    let store = DiskFileStore::new(link.join("below/../files")).unwrap();
    store.write("a.txt", "x", WriteMode::Replace).await.unwrap();
    assert!(real.join("files/a.txt").is_file());
    assert_eq!(store.root(), fs::canonicalize(real.join("files")).unwrap());
}

/// The errors go to the model, so they do not tell where the files are.
#[tokio::test]
async fn no_error_names_the_place_of_the_root() {
    let folder = tempfile::tempdir().unwrap();
    let store = DiskFileStore::new(folder.path()).unwrap();
    store.write("file", "x", WriteMode::Replace).await.unwrap();
    fs::write(folder.path().join("blob"), [0x80]).unwrap();
    symlink(std::path::MAIN_SEPARATOR_STR, folder.path().join("link")).unwrap();
    let long = "x".repeat(300);
    let place = folder.path().file_name().unwrap().to_str().unwrap();
    for path in ["file/below", "blob", "link", "link/etc", "../x", &long] {
        let error = store.read(path).await.unwrap_err();
        assert!(!format!("{error} {error:?}").contains(place));
    }
}

/// Windows has no pipe in a folder, and no rights of this form.
#[cfg(unix)]
mod unix {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    use tokio::time::timeout;

    use super::*;

    /// The read of a pipe would wait for ever.
    #[tokio::test]
    async fn a_pipe_is_not_a_file() {
        let folder = tempfile::tempdir().unwrap();
        let pipe = folder.path().join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        let store = DiskFileStore::new(folder.path()).unwrap();
        let work = async {
            assert_eq!(store.read("pipe").await.unwrap(), None);
            assert!(!store.has_file("pipe").await.unwrap());
            assert!(!store.delete("pipe").await.unwrap());
            assert_eq!(store.list("").await.unwrap(), []);
            let written = store.write("pipe", "x", WriteMode::Replace).await;
            assert!(is_refused(&written));
        };
        timeout(Duration::from_secs(10), work).await.unwrap();
    }

    #[tokio::test]
    async fn a_private_file_stays_private() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("key.txt");
        fs::write(&file, "old").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        let store = DiskFileStore::new(folder.path()).unwrap();
        let written = store.write("key.txt", "new", WriteMode::Replace).await;
        written.unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "new");
        let rights = fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(rights & 0o777, 0o600);
    }
}
