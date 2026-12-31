//! Many calls at the same time lose nothing.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{ContextProvider, Session, ToolContext, Turn};
use agent_framework_harness::files::{DiskFileStore, FileError, FileStore, WriteMode};
use agent_framework_harness::{FileAccessProvider, FileMemoryProvider};
use serde_json::{Value, json};
use tokio::task::JoinSet;
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(60);

async fn turn(provider: &dyn ContextProvider) -> Turn {
    let mut turn = Turn::default();
    turn.session = Session::with_id("s");
    provider.before_run(&mut turn).await.unwrap();
    turn
}

/// Starts a tool as the loop does it for each call of an answer.
fn start(calls: &mut JoinSet<String>, turn: &Turn, name: &str, arguments: Value) {
    let tool = turn.tools.iter().find(|tool| tool.name() == name);
    let tool = tool.unwrap().clone();
    let arguments: JsonMap = serde_json::from_value(arguments).unwrap();
    calls.spawn(async move {
        let contents = tool.invoke(arguments, ToolContext::default()).await;
        let contents = contents.unwrap();
        contents.iter().filter_map(Content::as_text).collect()
    });
}

async fn text(store: &dyn FileStore, path: &str) -> String {
    store.read(path).await.unwrap().unwrap()
}

/// Two providers with two stores for one folder change one file. All changes must be there at the end.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn parallel_edits_of_one_file_on_the_disk_all_stay() {
    let folder = tempfile::tempdir().unwrap();
    let store = || Arc::new(DiskFileStore::new(folder.path()).unwrap());
    let before = (0..60).fold(String::new(), |text, number| {
        text + &format!("<{number}>\n")
    });
    let main = store();
    main.write("a/f.txt", &before, WriteMode::Replace)
        .await
        .unwrap();
    let turns = [
        turn(&FileAccessProvider::new(store())).await,
        turn(&FileAccessProvider::new(store())).await,
    ];
    let mut calls = JoinSet::new();
    for number in 0..60 {
        let edit = json!({
            "file_name": "a/f.txt",
            "old_string": format!("<{number}>"),
            "new_string": format!("[{number}]"),
        });
        start(&mut calls, &turns[number % 2], "file_access_replace", edit);
    }
    for answer in timeout(LIMIT, calls.join_all()).await.unwrap() {
        assert!(answer.starts_with("Replaced 1 "), "{answer}");
    }
    let after = before.replace('<', "[").replace('>', "]");
    assert_eq!(text(&*main, "a/f.txt").await, after);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_list_of_notes_has_all_notes_of_parallel_calls() {
    let folder = tempfile::tempdir().unwrap();
    let store = Arc::new(DiskFileStore::new(folder.path()).unwrap());
    let turn = turn(&FileMemoryProvider::new(Arc::<DiskFileStore>::clone(
        &store,
    )))
    .await;
    let mut calls = JoinSet::new();
    for number in 10..50 {
        let note = json!({
            "file_name": format!("n{number}.md"), "content": "x", "description": format!("d{number}"),
        });
        start(&mut calls, &turn, "file_memory_write", note);
    }
    timeout(LIMIT, calls.join_all()).await.unwrap();
    let lines = (10..50).map(|number| format!("- **n{number}.md**: d{number}\n"));
    let expected = format!("# Memory Index\n\n{}", lines.collect::<String>());
    assert_eq!(text(&*store, "s/memories.md").await, expected);
}

/// Only one of many callers can make a file, and the file has the text of this one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_one_caller_makes_a_new_file() {
    let folder = tempfile::tempdir().unwrap();
    for round in 0..30 {
        let name = format!("f{round}.txt");
        let mut writes = JoinSet::new();
        for number in 0..8 {
            let store = DiskFileStore::new(folder.path()).unwrap();
            let (name, content) = (name.clone(), number.to_string());
            writes.spawn(async move {
                let written = store.write(&name, &content, WriteMode::CreateNew).await;
                match written {
                    Ok(()) => Some(content),
                    Err(FileError::AlreadyExists(_)) => None,
                    Err(error) => panic!("{error}"),
                }
            });
        }
        let winners = timeout(LIMIT, writes.join_all()).await.unwrap();
        let winners: Vec<_> = winners.into_iter().flatten().collect();
        assert_eq!(winners.len(), 1);
        let store = DiskFileStore::new(folder.path()).unwrap();
        assert_eq!(text(&store, &name).await, winners[0]);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reader_never_sees_a_part_of_a_file() {
    let folder = tempfile::tempdir().unwrap();
    let store = DiskFileStore::new(folder.path()).unwrap();
    let texts = ["a".repeat(300_000), "b".repeat(200_000)];
    let write = async |text: &str| {
        let written = store.write("f.txt", text, WriteMode::Replace).await;
        written.unwrap();
    };
    write(&texts[0]).await;
    let (reader, known) = (store.clone(), texts.clone());
    let reads = tokio::spawn(async move {
        for _ in 0..200 {
            let text = text(&reader, "f.txt").await;
            assert!(known.contains(&text), "{} letters", text.len());
            // No list shows the file that is not complete yet.
            assert_eq!(reader.list("").await.unwrap().len(), 1);
        }
    });
    let mut round = 0;
    while !reads.is_finished() {
        round += 1;
        write(&texts[round % 2]).await;
    }
    reads.await.unwrap();
    // And none stays.
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
}

/// The run stops while a tool works. Its change must end before the next one starts, or it would come back later.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_change_that_nobody_waits_for_does_not_destroy_the_next_one() {
    let folder = tempfile::tempdir().unwrap();
    let store = Arc::new(DiskFileStore::new(folder.path()).unwrap());
    let turn = turn(&FileAccessProvider::new(Arc::<DiskFileStore>::clone(
        &store,
    )))
    .await;
    for round in 0..50 {
        let file =
            |content: String| json!({"file_name": "f.txt", "content": content, "overwrite": true});
        let mut first = JoinSet::new();
        start(
            &mut first,
            &turn,
            "file_access_write",
            file("old".repeat(9000)),
        );
        tokio::task::yield_now().await;
        first.shutdown().await;
        let mut second = JoinSet::new();
        let new = format!("new {round}");
        start(&mut second, &turn, "file_access_write", file(new.clone()));
        timeout(LIMIT, second.join_all()).await.unwrap();
        assert_eq!(text(&*store, "f.txt").await, new);
    }
}
