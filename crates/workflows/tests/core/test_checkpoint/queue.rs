//! Saves with the same id wait for each other.
//!
//! The runtime of these tests has one thread for files, and a gate holds it. So a save that began cannot write before the gate opens.

use std::future::poll_fn;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::task::Poll;

use agent_framework_workflows::{CheckpointStorage as _, FileCheckpointStorage};
use tokio::runtime::{Builder, Runtime};

use super::empty;
use crate::helpers::{TempFolder, soon};
use crate::logs::logs_during;

const ID: &str = "shared-id";

fn runtime() -> Runtime {
    let mut build = Builder::new_multi_thread();
    build.enable_all().max_blocking_threads(1).worker_threads(2);
    build.build().unwrap()
}

/// Holds the thread for files until the sender is used or dropped.
fn gate() -> Sender<()> {
    let (open, opened) = channel();
    tokio::task::spawn_blocking(move || opened.recv());
    open
}

/// Saves with the shared id. The name shows which save won.
async fn save(storage: &FileCheckpointStorage, name: &str) {
    let mut one = empty(name);
    one.checkpoint_id = ID.into();
    storage.save(&one).await.unwrap();
}

async fn winner(storage: &FileCheckpointStorage) -> String {
    storage.load(ID).await.unwrap().workflow_name
}

/// Lets a future work until it must wait.
async fn begin<F: Future + ?Sized>(mut work: std::pin::Pin<&mut F>) {
    let waits = poll_fn(|task| Poll::Ready(work.as_mut().poll(task).is_pending())).await;
    assert!(waits);
}

/// No draft is left over.
fn is_clean(folder: &TempFolder) {
    let files = std::fs::read_dir(&folder.0).unwrap().flatten();
    let drafts = files.filter(|file| file.file_name().to_string_lossy().starts_with(".maf-ckpt-"));
    assert_eq!(drafts.count(), 0);
}

#[test]
fn test_file_checkpoint_storage_concurrent_saves_same_id() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    Runtime::new().unwrap().block_on(async {
        let saves = (0..50).map(|_| save(&storage, "test-workflow"));
        soon(futures_util::future::join_all(saves)).await;
        assert_eq!(winner(&storage).await, "test-workflow");
    });
    is_clean(&folder);
}

#[test]
fn test_file_checkpoint_storage_concurrent_saves_across_instances() {
    let folder = TempFolder::new();
    let storages = [folder.storage(), folder.storage()];
    Runtime::new().unwrap().block_on(async {
        let saves = (0..50).map(|index| save(&storages[index % 2], "test-workflow"));
        soon(futures_util::future::join_all(saves)).await;
        assert_eq!(winner(&storages[0]).await, "test-workflow");
    });
    is_clean(&folder);
}

#[test]
fn test_file_checkpoint_storage_cancel_drains_before_releasing() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    runtime().block_on(async {
        let open = gate();
        {
            let first = std::pin::pin!(save(&storage, "workflow-a"));
            begin(first).await;
        }
        // The caller of the first save is gone, but its write still comes first.
        let mut second = std::pin::pin!(save(&storage, "workflow-b"));
        begin(second.as_mut()).await;
        open.send(()).unwrap();
        soon(second).await;
        assert_eq!(winner(&storage).await, "workflow-b");
    });
}

#[test]
fn test_file_checkpoint_storage_repeated_cancellation_still_drains() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    runtime().block_on(async {
        let open = gate();
        let shared = Arc::clone(&storage);
        let task = tokio::spawn(async move { save(&shared, "drained").await });
        while !task.is_finished() {
            tokio::task::yield_now().await;
            task.abort();
        }
        let begun = task.await.is_err();
        assert!(begun);
        open.send(()).unwrap();
        // The write of an aborted task is complete or did not begin. It is never half a file.
        save(&storage, "next").await;
        assert_eq!(winner(&storage).await, "next");
    });
    is_clean(&folder);
}

#[test]
fn test_file_checkpoint_storage_queued_saves_do_not_occupy_executor_threads() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    runtime().block_on(async {
        let open = gate();
        let mut saves: Vec<_> = ["w0", "w1", "w2"]
            .iter()
            .map(|name| Box::pin(save(&storage, name)))
            .collect();
        for one in &mut saves {
            begin(one.as_mut()).await;
        }
        // This work comes after the first save. The other saves wait for their turn and not in a thread.
        let path = folder.0.join(format!("{ID}.json"));
        let read = tokio::task::spawn_blocking(move || std::fs::read_to_string(path));
        open.send(()).unwrap();
        let text = soon(read).await.unwrap().unwrap();
        assert!(text.contains("\"w0\""), "{text}");
        soon(futures_util::future::join_all(saves)).await;
        assert_eq!(winner(&storage).await, "w2");
    });
}

#[test]
fn test_file_checkpoint_storage_cancel_before_submission_writes_nothing() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    runtime().block_on(async {
        let open = gate();
        let mut holder = Box::pin(save(&storage, "holder"));
        begin(holder.as_mut()).await;
        let mut queued = Box::pin(save(&storage, "cancelled"));
        begin(queued.as_mut()).await;
        drop(queued);
        open.send(()).unwrap();
        soon(holder).await;
        assert_eq!(winner(&storage).await, "holder");
    });
}

#[test]
fn test_file_checkpoint_storage_cancelling_a_queued_save_does_not_let_the_next_overtake() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    runtime().block_on(async {
        let open = gate();
        let mut holder = Box::pin(save(&storage, "holder"));
        begin(holder.as_mut()).await;
        let mut queued = Box::pin(save(&storage, "cancelled"));
        begin(queued.as_mut()).await;
        let mut third = Box::pin(save(&storage, "third"));
        begin(third.as_mut()).await;
        drop(queued);
        begin(third.as_mut()).await;
        open.send(()).unwrap();
        soon(third).await;
        assert_eq!(winner(&storage).await, "third");
        soon(holder).await;
        assert_eq!(winner(&storage).await, "third");
    });
}

#[test]
fn test_file_checkpoint_storage_cancelled_worker_task_does_not_release_early() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    runtime().block_on(async {
        let open = gate();
        let mut holder = Box::pin(save(&storage, "holder"));
        begin(holder.as_mut()).await;
        drop(holder);
        let mut next = Box::pin(save(&storage, "next"));
        for _ in 0..20 {
            tokio::task::yield_now().await;
            begin(next.as_mut()).await;
        }
        open.send(()).unwrap();
        soon(next).await;
        assert_eq!(winner(&storage).await, "next");
    });
}

#[test]
fn test_file_checkpoint_storage_serializes_across_event_loops() {
    let folder = TempFolder::new();
    let work = |name: &'static str| {
        let storage = folder.storage();
        std::thread::spawn(move || {
            runtime().block_on(async {
                for _ in 0..20 {
                    soon(save(&storage, name)).await;
                }
            });
        })
    };
    let threads = [work("loop-0"), work("loop-1")];
    for thread in threads {
        thread.join().unwrap();
    }
    let last = runtime().block_on(winner(&folder.storage()));
    assert!(last.starts_with("loop-"));
    is_clean(&folder);
}

/// Leaves a save in a runtime that ends before the write begins. A second save of another runtime can wait behind it.
fn abandon(folder: &TempFolder, queued: bool) {
    let storage = folder.storage();
    let (first, second) = (runtime(), runtime());
    let open = first.block_on(async {
        let open = gate();
        begin(Box::pin(save(&storage, "abandoned")).as_mut()).await;
        open
    });
    if queued {
        let storage = folder.storage();
        second.block_on(async {
            let mut waits = Box::pin(save(&storage, "queued"));
            begin(waits.as_mut()).await;
        });
    }
    second.shutdown_background();
    first.shutdown_background();
    drop(open);
    runtime().block_on(async {
        soon(save(&storage, "later")).await;
        assert_eq!(winner(&storage).await, "later");
    });
}

#[test]
fn test_file_checkpoint_storage_abandoned_loop_does_not_own_destination_forever() {
    abandon(&TempFolder::new(), false);
}

#[test]
fn test_file_checkpoint_storage_shutdown_before_the_write_starts_does_not_hang() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let runtime = runtime();
    let open = runtime.block_on(async {
        let open = gate();
        let shared = Arc::clone(&storage);
        let save = tokio::spawn(async move { save(&shared, "victim").await });
        while !save.is_finished()
            && tokio::runtime::Handle::current()
                .metrics()
                .num_alive_tasks()
                == 0
        {
            tokio::task::yield_now().await;
        }
        open
    });
    drop(open);
    // The end of a runtime waits only for the work that began.
    runtime.shutdown_timeout(std::time::Duration::from_secs(10));
    self::runtime().block_on(soon(save(&storage, "after")));
}

#[test]
fn test_file_checkpoint_storage_abandoned_loop_while_queued_releases_the_destination() {
    abandon(&TempFolder::new(), true);
}

#[test]
fn test_file_checkpoint_storage_graceful_shutdown_releases_a_queued_save() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let holder = runtime();
    holder.block_on(async {
        let open = gate();
        let mut first = Box::pin(save(&storage, "holder"));
        begin(first.as_mut()).await;
        // Another runtime waits behind the first save and ends in the usual way.
        let other = folder.storage();
        let thread = std::thread::spawn(move || {
            let mut build = Builder::new_current_thread();
            let runtime = build.enable_all().build().unwrap();
            runtime.block_on(async {
                let mut queued = Box::pin(save(&other, "queued"));
                begin(queued.as_mut()).await;
            });
        });
        thread.join().unwrap();
        open.send(()).unwrap();
        soon(first).await;
        soon(save(&storage, "after")).await;
        assert_eq!(winner(&storage).await, "after");
    });
}

#[test]
fn test_file_checkpoint_storage_abandonment_mid_chain_keeps_the_queue_ordered() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let abandoned = runtime();
    runtime().block_on(async {
        let open = gate();
        let mut holder = Box::pin(save(&storage, "holder"));
        begin(holder.as_mut()).await;
        let other = folder.storage();
        let middle = abandoned.spawn(async move { save(&other, "abandoned").await });
        let mut successor = Box::pin(save(&storage, "successor"));
        begin(successor.as_mut()).await;
        abandoned.shutdown_background();
        assert!(middle.await.is_err());
        open.send(()).unwrap();
        soon(successor).await;
        assert_eq!(winner(&storage).await, "successor");
        soon(holder).await;
        assert_eq!(winner(&storage).await, "successor");
    });
}

/// A folder with the name of the file, so the file cannot get its name.
fn block(folder: &TempFolder) -> std::path::PathBuf {
    let path = folder.0.join(format!("{ID}.json"));
    std::fs::create_dir_all(path.join("full")).unwrap();
    path
}

#[test]
fn test_file_checkpoint_storage_write_failing_during_drain_is_reported() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let blocked = block(&folder);
    let mut one = empty("failing");
    one.checkpoint_id = ID.into();
    // The log of the test belongs to its thread, so everything but the files runs there.
    let mut build = Builder::new_current_thread();
    let runtime = build.enable_all().max_blocking_threads(1).build().unwrap();
    let ((), logs) = runtime.block_on(logs_during(async {
        let open = gate();
        begin(storage.save(&one).as_mut()).await;
        drop(open);
        // The next save waits for the end of the failed one.
        soon(storage.save(&one)).await.unwrap_err();
    }));
    let reported = |line: &String| line.contains("failed after its caller went away");
    assert!(logs.iter().any(reported), "{logs:?}");
    std::fs::remove_dir_all(blocked).unwrap();
}

#[tokio::test]
async fn test_file_checkpoint_storage_failed_save_releases_the_destination() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let blocked = block(&folder);
    let mut one = empty("fails");
    one.checkpoint_id = ID.into();
    let error = storage.save(&one).await.unwrap_err();
    let text = error.message();
    assert!(text.contains("A checkpoint cannot be saved"), "{text}");
    std::fs::remove_dir_all(blocked).unwrap();
    soon(save(&storage, "after-failure")).await;
    assert_eq!(winner(&storage).await, "after-failure");
}

/// Python counts its five tries. Here the test sees that the save gives up, and that nothing stays.
#[tokio::test]
async fn test_file_checkpoint_storage_replace_retry_gives_up_and_releases() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let blocked = block(&folder);
    let mut one = empty("never-lands");
    one.checkpoint_id = ID.into();
    soon(storage.save(&one)).await.unwrap_err();
    is_clean(&folder);
    std::fs::remove_dir_all(blocked).unwrap();
    soon(save(&storage, "after-the-lock")).await;
}

#[cfg(unix)]
#[tokio::test]
async fn test_file_checkpoint_storage_temp_cleanup_failure_does_not_mask_the_write_error() {
    use std::os::unix::fs::PermissionsExt as _;
    let folder = TempFolder::new();
    let storage = folder.storage();
    let allow = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(&folder.0, mode).unwrap();
    };
    allow(0o555);
    if std::fs::write(folder.0.join("probe"), "").is_ok() {
        // The user of this test can write everywhere, so nothing can fail.
        return;
    }
    let mut one = empty("fails");
    one.checkpoint_id = ID.into();
    // The draft cannot be made, and so it cannot be removed either.
    let (result, logs) = logs_during(storage.save(&one)).await;
    allow(0o755);
    let text = result.unwrap_err().to_string().to_lowercase();
    assert!(text.contains("permission denied"), "{text}");
    drop(logs);
    soon(save(&storage, "after-failure")).await;
    assert_eq!(winner(&storage).await, "after-failure");
}

#[tokio::test]
async fn test_file_checkpoint_storage_concurrent_delete() {
    let folder = TempFolder::new();
    let (storage, other) = (folder.storage(), folder.storage());
    for _ in 0..20 {
        save(&storage, "test-workflow").await;
        let (one, two) = tokio::join!(storage.delete(ID), other.delete(ID));
        assert_ne!(one.unwrap(), two.unwrap());
    }
}
