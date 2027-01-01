//! Notes in files.

use std::fs;
use std::sync::Arc;

use agent_framework_core::types::ErrorKind;
use agent_framework_durable::FileJournal;
use agent_framework_durable::journal::{Claim, JournalStore as _};
use serde_json::json;

use super::{journal, key, ours, wait};

/// All files below a folder.
fn files(folder: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.push(path);
        }
    }
    found
}

#[tokio::test]
async fn notes_survive_the_program_and_leave_one_file() {
    let folder = tempfile::tempdir().unwrap();
    let open = || Arc::new(FileJournal::new(folder.path()).unwrap());
    let (first, _) = journal(open());
    let turn = ours(first.claim(&key()).await.unwrap());
    for _ in 0..5 {
        assert!(turn.renew().await.unwrap());
    }
    turn.finish(json!("done")).await.unwrap();
    assert_eq!(files(folder.path()).len(), 1);
    let (second, _) = journal(open());
    let claim = second.claim(&key()).await.unwrap();
    assert!(matches!(claim, Claim::Finished(answer) if answer == json!("done")));
    second.forget(&key()).await.unwrap();
    assert_eq!(files(folder.path()).len(), 0);
}

/// The ids of a program can have the name of a person, and a file name is seen by more people than its content.
#[cfg(unix)]
#[tokio::test]
async fn names_are_hashes_and_only_the_owner_reads_the_files() {
    use std::os::unix::fs::PermissionsExt;

    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("notes");
    let (journal, _) = journal(Arc::new(FileJournal::new(&root).unwrap()));
    ours(journal.claim(&key()).await.unwrap());
    let files = files(&root);
    let [file] = files.as_slice() else {
        panic!("{files:?}");
    };
    let shown = file.strip_prefix(&root).unwrap().to_str().unwrap();
    assert!(
        !shown.contains("writer") && !shown.contains("k1"),
        "{shown}"
    );
    let mode = |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&root), mode(file)), (0o700, 0o600));
}

/// A power failure can leave work that is not finished. It changes nothing.
#[tokio::test]
async fn half_a_write_changes_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let (journal, clock) = journal(Arc::new(FileJournal::new(folder.path()).unwrap()));
    let turn = ours(journal.claim(&key()).await.unwrap());
    fs::write(folder.path().join("work").join("half"), "17").unwrap();
    assert!(turn.renew().await.unwrap());
    // The new file is there, and the old one was not removed.
    let file = files(folder.path());
    let newest = file.iter().find(|file| !file.ends_with("half")).unwrap();
    let old = newest.with_file_name(format!("{:020}", 1));
    fs::copy(newest, old).unwrap();
    assert!(turn.renew().await.unwrap());
    wait(&clock);
    ours(journal.claim(&key()).await.unwrap());
}

/// A program that died in the middle of a write left the text of a conversation. A file of the system stops nobody.
#[tokio::test]
async fn a_purge_removes_the_work_of_a_dead_program() {
    let folder = tempfile::tempdir().unwrap();
    let store = FileJournal::new(folder.path()).unwrap();
    let work = folder.path().join("work");
    fs::write(work.join("half"), "17\nprivate").unwrap();
    fs::create_dir(work.join("turn")).unwrap();
    fs::write(work.join("turn").join("1"), "17\nprivate").unwrap();
    fs::write(folder.path().join(".DS_Store"), "").unwrap();
    let now = std::time::SystemTime::now();
    store.purge(now).await.unwrap();
    assert_eq!(files(&work).len(), 2, "somebody can still work on them");
    let later = now + std::time::Duration::from_hours(25);
    store.purge(later).await.unwrap();
    assert_eq!(files(&work).len(), 0);
    assert_eq!(fs::read_dir(&work).unwrap().count(), 0);
}

#[tokio::test]
async fn an_error_does_not_have_the_path() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("SECRET-NAME");
    fs::write(&file, "").unwrap();
    let error = FileJournal::new(&file).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Storage);
    assert!(
        !format!("{error:?} {error}").contains("SECRET"),
        "{error:?}"
    );
}

/// The purge reads an old note, and then another worker takes the turn. A pipe in the place of the note holds the purge there.
#[cfg(unix)]
#[tokio::test]
async fn a_purge_does_not_remove_a_turn_that_somebody_took_in_between() {
    use std::io::Write as _;
    use std::time::{Duration, SystemTime};

    use agent_framework_durable::journal::JournalNote;
    use agent_framework_testkit::in_time;

    let folder = tempfile::tempdir().unwrap();
    let store = FileJournal::new(folder.path()).unwrap();
    let now = SystemTime::now();
    let note = |text: &str, expires| JournalNote::new(text, expires);
    let old = note("old", now - Duration::from_secs(1));
    let old = store.write(&key(), None, old).await.unwrap().unwrap();
    let [file] = files(folder.path()).try_into().unwrap();
    fs::remove_file(&file).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&file).status();
    assert!(made.unwrap().success());

    let purge = tokio::spawn({
        let store = store.clone();
        async move { store.purge(now).await }
    });
    // It opens when the purge opens the other side.
    let pipe = tokio::task::spawn_blocking(move || fs::OpenOptions::new().write(true).open(file));
    let mut pipe = in_time(pipe).await.unwrap().unwrap();
    let new = note("new", now + Duration::from_hours(1));
    let new = store.write(&key(), Some(&old), new).await.unwrap().unwrap();
    pipe.write_all(b"17\nold").unwrap();
    drop(pipe);
    in_time(purge).await.unwrap().unwrap();

    let left = store.read(&key()).await.unwrap().unwrap();
    assert_eq!((left.text.as_str(), &left.revision), ("new", &new));
}

/// A program can die in the middle of a purge. The mark that it left is no note, and the next worker starts anew.
#[tokio::test]
async fn half_a_purge_is_no_note() {
    use std::time::{Duration, SystemTime};

    let folder = tempfile::tempdir().unwrap();
    let store = Arc::new(FileJournal::new(folder.path()).unwrap());
    let (journal, _) = journal(Arc::clone(&store) as _);
    ours(journal.claim(&key()).await.unwrap());
    let [file] = files(folder.path()).try_into().unwrap();
    let number: u64 = file.file_name().unwrap().to_str().unwrap().parse().unwrap();
    let mark = file.with_file_name(format!("{:020}", number + 1));
    fs::write(&mark, "0\n").unwrap();
    assert!(store.read(&key()).await.unwrap().is_none());
    let turn = ours(journal.claim(&key()).await.unwrap());
    assert!(turn.renew().await.unwrap());
    // The next purge also removes what the dead one left.
    store
        .purge(SystemTime::now() + Duration::from_hours(25))
        .await
        .unwrap();
    assert_eq!(files(folder.path()).len(), 0);
}

/// The clock went back, so the numbers of the new turn meet the ones of the old turn.
#[tokio::test]
async fn a_worker_of_a_removed_turn_never_writes_into_the_new_one() {
    use std::time::{Duration, SystemTime};

    use agent_framework_durable::journal::JournalNote;

    let folder = tempfile::tempdir().unwrap();
    let store = FileJournal::new(folder.path()).unwrap();
    let note = |text| JournalNote::new(text, SystemTime::now() + Duration::from_hours(1));
    let old = store.write(&key(), None, note("old")).await.unwrap();
    let [file] = files(folder.path()).try_into().unwrap();
    let number = file.file_name().unwrap().to_owned();
    store.remove(&key()).await.unwrap();
    store.write(&key(), None, note("new")).await.unwrap();
    let [file] = files(folder.path()).try_into().unwrap();
    fs::rename(&file, file.with_file_name(number)).unwrap();

    let late = store.write(&key(), old.as_deref(), note("late")).await;
    assert_eq!(late.unwrap(), None);
    let left = store.read(&key()).await.unwrap().unwrap();
    assert_eq!(left.text, "new");
    // The worker of the new turn goes on.
    let next = store
        .write(&key(), Some(&left.revision), note("next"))
        .await;
    assert!(next.unwrap().is_some());
}
